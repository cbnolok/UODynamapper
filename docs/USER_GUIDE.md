# User guide

How to use Dynamapper once it runs: moving around, the windows and what their settings are for, and the files behind them.
Not running yet? Start with the [quick start](../README.md#quick-start); if it fails, see [troubleshooting](USER_TROUBLESHOOTING.md).

- [Move around](#move-around)
- [Windows](#windows)
- [Choose the picture](#choose-the-picture)
- [Packages](#packages)
- [Settings and files](#settings-and-files)
- [Command line and environment variables](#command-line-and-environment-variables)

Most settings have a hover text in the program. This page says what each group is for. Linked pages that a release archive leaves out are in the [repository](https://github.com/cbnolok/UODynamapper).

## Move around

Hold **W**, **A**, **S** or **D**, or hold the right mouse button to walk toward the cursor. The mouse wheel zooms. All keys are in [Keybindings](keybindings.md).

How you move depends on the player's look, chosen in World Scene (**F4**):

| Look | Movement |
|---|---|
| Hidden (the default), Marker | Free: 20 tiles a second, through walls, at the height you set with `PageUp` and `PageDown`. |
| Human, Human (female), Human on Horse | As in the game: walks or runs at the client's pace, climbs stairs and bridges, stops at walls. |

**Move Speed** (F2 → Graphics) multiplies both. Hold `Left Shift` to run with a drawn body.

To go somewhere at once:

- **Ctrl+G** opens Teleport. Fill in X, Y, Z and M, the map number: 0 Felucca, 1 Trammel, 2 Ilshenar, 3 Malas, 4 Tokuno, 5 Ter Mur.
- **Ctrl+T** switches the cursor to teleport mode. Each left click then moves you to the tile under the cursor. Press it again to go back.

The program reopens at the place, map and zoom where you left it.

### Cameras

The default camera follows the player and shows the game's own flat (orthographic) view. F2 → Graphics → World & Input has two switches, which can be combined:

- **Perspective Camera Mode** draws the same view with depth.
- **Free Camera Mode** detaches the camera from the player. The arrow keys pan it, and more keys raise and turn it: see [Free camera](keybindings.md#free-camera). The walking keys do nothing until you switch it off.

Below them, **Move the Map in Whole Pixels** (on by default) sets how the flat view follows you. On, the map moves over the screen in whole-pixel steps, so the art's textures keep their pixels and do not shimmer while you walk. Off, it moves smoothly by fractions of a pixel, and the art shimmers. The perspective camera always moves smoothly, so the switch is greyed out with it.

## Windows

| Key | Window | For |
|---|---|---|
| F1 | Keybindings Help | the keys in use |
| F2 | [Options](#options-f2) | art sources, speed, animation, cameras, what is drawn |
| F3 | [Shading Controls](#shading-controls-f3) | the render style and its light, colour and terrain settings |
| F4 | [World Scene](#world-scene-f4) | time of day, light level, the player's look and height, scene files |
| F5 | [Effects](#effects-f5) | play spells and effects |
| Ctrl+G | Teleport | go to coordinates |
| Ctrl+U | [Open Gump](#gumps-and-paperdoll-ctrlu) | view a gump, or dress a paperdoll |

Changes apply at once and are saved for the next start. **Esc** closes the windows, except Shading Controls: press F3 again or its close button.

### Options (F2)

The **Graphics** tab has three groups:

- **Performance:** the frame limiter and VSync, anti-aliasing, and [which client's art and land to draw](#art-and-land-sources), with the season and the gump source.
- **Texture:** smooth transitions between terrain types, for Classic land (off by default) and for Enhanced and Kingdom Reborn land (on), and the video memory that the Enhanced transitions may take.
- **World & Input:** movement, [creature animation](#creature-animation), overlays, cameras, and [what is drawn](#floors-caves-and-items): items, lights, floors and caves.

The **UI** tab sizes the windows and each overlay.

### Shading Controls (F3)

Pick the **Render Style** at the top: Classic, Enhanced, KR-like or UOD-Painterly. The style changes light, colour and shadows. It never changes the art and land sources, which stay as set in Options.

Below it, the settings of the style in use:

- **Whole scene:** tone and colour, texture filtering, night, local lights, fog. **Lights under Roofs** sets how roofs and walls hold the light of lamps back; **Player's Floor Rule** (KR-like and UOD-Painterly) sets what **Show Only the Player's Floor** cuts away.
- **Terrain and water:** the sun, relief, water animation, breaking up repeated ground textures.
- **Standard art** and **KR-style art:** shadows and light on items and creatures, and how sharp the creatures are.

A greyed-out control does nothing in the current style; its hover text says why. **Show advanced raw shader knobs** opens the raw values for experiments.

Each style keeps its own settings for morning, afternoon, night and cave, so tune night while it is night. Your edits are saved when you close F3 or F4, or quit. **Undo to Last Saved** drops the edits made since; **Reset Current Preset to Factory Defaults** restores the style as shipped for the current time of day.

### World Scene (F4)

What a game server or a player would change:

- **Time and light:** morning, afternoon, night or cave, and the light level from 0 (full day) to 30 (dark). Buttons set the usual levels for day, night and dungeon.
- **Player:** hidden, a marker, or a human on foot or on a horse. For another body, such as a creature, set `player_body` and `player_mount_body` in `core.toml` ([where](#settings-and-files)), with `hide_player = false`.
- **Height:** the player's z, to look at the floors of a building or at a cave under a town. **Show Only the Player's Floor** hides what is above.
- **Scene folder:** places your own items, houses, boats, creatures, lights and effects over the map from text files. See [Scene files](scene_files.md).

### Effects (F5)

Plays the game's spells and effects, to see how they look. It needs `effects_ec.uddp` for the particles; the Classic frames show without it.

- **Spells** lists the spells by name, **Effects** the items that have particles, **Particle Effects** those that a game server can name.
- **Target:** the player, a place on the ground or a creature placed by a scene. For the last two, click on it in the map.
- **Repeat every** plays it again and again. **Clear** takes away what the window has played.
- **All fields** sets what a game server sends: the duration, hue, speed and blending.

If you see frames instead of particles, press **Show Particle Effects** in the window, or change **Show Effects As** in [Options](#floors-caves-and-items).

### Gumps and paperdoll (Ctrl+U)

Gumps are the game's interface pictures. The paperdoll is the dressed figure of a character.

This window needs `load_gumps = true` in `runtime_assets.toml` ([where it is](#settings-and-files)), the gump packages, and a restart.

- Write a gump's ID and press **Open** to see it.
- **Background** puts a colour behind the pictures, to check their edges.
- Tick **Paperdoll** to dress a human, elf or gargoyle: write an item and a hue in each row, then **Open Paperdoll**.
- With Enhanced gumps, the paperdoll can use the client's 3D-style frames or its flat gumps.
- Right-click a garment worn under a robe to show or hide it under that robe, or to go back to the measured default. The choice is saved.

Options (F2) picks the client the pictures come from: **Gumps and paperdoll**, Classic or Enhanced.

### Overlays and the tile inspector

The text over the map shows your position, the zoom, the frame rate and memory use, the tile under the cursor and the program's messages. Turn the parts on or off in F2 → Graphics → World & Input, under **Show Performance Overlay**. The messages always show, and the inspector below needs **Tile inspector** on.

Press **I** for the tile inspector. For the tile under the cursor it shows the land and up to three items, each with its ID, height, name, hue and the client whose art draws it. It also describes the object you point at, and names what a scene placed.

A box at the bottom right counts the shaders still compiling. Something new may show only once its shader is ready, mostly at the first start.

## Choose the picture

### Art and land sources

**Art Texture Source** draws items and creatures; **Land Texture Source** draws the ground. Both offer Classic and Enhanced; land also offers Kingdom Reborn. They are independent, and any combination works with any style. [Compare them](SHOWCASE.md#mixing-classic-art-with-enhanced-and-kr-terrain).

If the package of a source is missing, another source is drawn in its place, and the land list marks the missing one.

### Seasons

**Season / profile** (F2 → Graphics) swaps trees, plants and land for those of spring, summer, fall, winter or desolation, as the Classic client does. Your own profiles go into `LandRoutes.kdl`, which can also draw any land or item with another one: see [the tables](#tables-you-can-change).

### Creature animation

The clients show a few frames per step. These choices, in F2 → Graphics → World & Input, smooth that:

| Setting | Choose |
|---|---|
| Mobile In-Between Frames | **Crossfade** (default) blends two frames. **RIFE x2** and **x4** make one or three new frames between them with a neural network on the GPU. **Off** shows the frames as the clients do. |
| Mobile Upscale | Doubles the resolution while you are zoomed in, with the SPAN network on the GPU. **Balanced** leaves out the largest creatures, **Always** takes them too. **Off** by default. |
| Upscaled Outline, Frame Encoding | Fine detail of the frames made this way. The defaults are the fast choices. |
| Mobile Walk Pace | **Match the ground** (default) plays a walk at the speed that keeps the feet from sliding. **Client timing** plays it as the clients do. |
| Mobile Stop | Whether the legs finish their movement when a walk ends. |

*Mobile* is the game's word for creatures and characters. [The showcase](SHOWCASE.md#rife-frame-interpolation) compares these modes in motion.

### Floors, caves and items

- **Show Only the Player's Floor** removes the roof and the floors above you. **Only the Player's Building** keeps the roofs of the buildings around.
- **Clip Mobiles Under Roofs** (default on) hides the parts of a creature standing under a roof or an upper floor that rise above it, such as a daemon's wing tips over the ridge; under a porch's roof its legs stay. A creature at the edge of a roof, below an eave or on a porch's front row, is not clipped: the roof covers what lies behind it. The Classic clients do not clip: turn it off to see them as there. Nothing is clipped while that roof is hidden or with Render Static Items off, and the hidden parts still cast their shadows.
- **Caves** can stay hidden until you enter, as in the clients, or be drawn over the map, connected to their mouths. To see a cave from inside, turn on **Show Only the Player's Floor**; **Around the Player's Cave** then dims or blackens what lies outside.
- **Render Static Items** draws everything that stands on the land. **Animate Them** plays torches, fountains and the like, and moves the particle effects.
- **Render Static Light Decals** draws the glow of lamps, fires and windows.
- **Show Effects As** concerns Enhanced art: how fires, waterfalls, moongates, spells and the like are drawn. **Animation Frames** (default) shows pictures that follow each other, as in the Classic client. **Particle Effects** shows the particles of the Enhanced Client, and frames where it has none. **Both** shows the particles over the frames. Classic art always shows frames.
- **Effect Frames** picks the pictures of those frames. **Enhanced** (default) takes the painted ones of the Enhanced Client where it has them, as for waterfalls, lava falls, torches and arrows, else the Classic ones. **Classic** always takes the Classic ones.

## Packages

Dynamapper reads converted packages (`.uddp` files), not the client's own files. The [converter](../tools/udd-conv-gui/README.md#quick-convert) makes them. It needs at least `tilemeta.uddp`, `tex_land_cc.uddp` and one map; the rest adds features.

| Package | Gives |
|---|---|
| `tilemeta.uddp` | item and land data (**required**) |
| `tex_land_cc.uddp` | Classic land (**required**) |
| `map0.uddp` to `map5.uddp` | the maps (**one required**) |
| `statics0.uddp` to `statics5.uddp` | buildings, trees and the other items of each map |
| `tex_art_cc.uddp` | Classic art |
| `tex_art_ec.uddp`, `tex_land_ec.uddp` | Enhanced art and land, and the Kingdom Reborn land; Enhanced art needs both |
| `tex_aux_ec.uddp` | masks and liquids of the Enhanced art and land |
| `mobile_anim_cc.uddp`, `mobile_anim_ec.uddp` | creatures and characters |
| `hues.uddp`, `world_lights.uddp` | dyed items, Classic light shapes |
| `multis.uddp` | houses and boats of [scene files](scene_files.md) |
| `gumps_cc.uddp`, `gumps_ec.uddp`, `paperdoll_ec.uddp` | the gump and paperdoll window |
| `effects_ec.uddp` | Enhanced particle effects |

## Settings and files

Two folders sit side by side:

- `assets/` holds the files the program came with. The program never writes there.
- `cache/` holds your saved settings and your copies. **A file in `cache/` wins over the same file in `assets/`.**

To change a setting by hand, close the program first: it saves its own values when it quits. Edit the file in `cache/settings/` if it is there, else the one in `assets/settings/`.

| File in `settings/` | Holds |
|---|---|
| `runtime_assets.toml` | `udd_path`, the package folder (default `uddp/`, counted from the folder the program is started in), and `load_gumps` (default `false`) |
| `keybindings.toml` | [the keys you can change](keybindings.md#change-a-key) |
| `graphics.toml` | sources, season, VSync, anti-aliasing, and `reduce_unfocused_fps`, which limits the program to 10 frames a second while another window is in use |
| `user_preferences.toml` | movement, cameras, frame limit, overlays, window scales |
| `world_rendering.toml` | animation, items, floors and caves |
| `core.toml` | the player's look, and what is written to the log |
| `session_state.toml` | your last place, zoom, window size and scene folder |
| `shaders/land.toml` | the settings of the four styles |

`graphics.toml`, `user_preferences.toml` and `session_state.toml` always have a copy in `cache/settings/` after the first run, so edit that one.

A mistake in a file under `assets/` stops the program with a message that names the file and the line. In `cache/settings/`, only the wrong value is replaced by its default; a file that cannot be read at all, such as one with a missing quote, is replaced whole at the next save.

### Tables you can change

`assets/runtime_specs/` holds tables with their instructions inside. Copy one to the same path under `cache/runtime_specs/` and edit the copy. A copy with a mistake is ignored, with a warning in the program, until you fix it.

| Table | Changes | Applies |
|---|---|---|
| `effects/Spells.kdl` | what each spell of the [Effects](#effects-f5) window shows | at the next start |
| `land/LandRoutes.kdl` | which land or item is drawn for another, and the season profiles | when saved |
| `land/LandTextureVariation.kdl` | which ground materials have their repetition broken up | at the next start |
| `lights/LightScale.kdl` | the size of the light of chosen items | at the next start |
| `lights/LightIdSprites.kdl` | how lights placed by a scene look outside Classic | at the next start |
| `mobiles/Sharpening.kdl` | sharpness and outline of creatures | when saved |
| `mobiles/Strides.kdl` | the length of a creature's step, where the measured one is wrong | when saved |
| `mobiles/Upscale.kdl` | which creatures Mobile Upscale takes | at the next start |
| `paperdoll/PaperdollOverrides.kdl` | what shows under a robe; the paperdoll's right-click menu writes it | at the next start |
| `paperdoll/PaperdollProfiles.kdl`, `WearableRules.kdl` | the bodies of the paperdoll, and the order its clothes are drawn in | at the next start |

### Back to the defaults

- **One style:** F3 → **Reset Current Preset to Factory Defaults**.
- **All settings:** close the program and delete `cache/settings/`, or one file in it.
- **The tables:** delete your copies under `cache/runtime_specs/`.

## Command line and environment variables

```sh
dynamapper --scene my_scene/
```

`--scene` loads a [scene folder](scene_files.md) at the start; `--help` lists the options.

| Variable | Effect |
|---|---|
| `WGPU_BACKEND` | on Windows, the graphics interface: `vulkan` or `dx12`. Unset, the program picks Vulkan first: see [DirectX 12](USER_TROUBLESHOOTING.md#directx-12-or-the-gpu-is-not-available-windows). |
| `DYNAMAPPER_CONTROL_SOCKET` | Linux and macOS: the path of a socket through which scripts drive the program. See [Driving a running preview](../scripts/dev-helpers/renderer/README.md). |

To export a map as a web page, use [`webmap-export-cli`](../tools/webmap-export-cli/README.md).
