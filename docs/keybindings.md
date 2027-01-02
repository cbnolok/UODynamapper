# Keybindings

Keys marked `*` [can be changed](#change-a-key). Keys do nothing while you type in a text field.

## Windows

| Key | Action |
|-----|--------|
| `F1` * | Keybindings Help |
| `F2` * | Options: art sources, animation, cameras, what is drawn |
| `F3` * | Shading Controls: render style, light, colour, terrain |
| `F4` * | World Scene: time of day, light level, player look and height, scene folder |
| `F5` * | Effects: play spells and effects on the player, a mobile or a place |
| `Ctrl + G` | Teleport to coordinates |
| `Ctrl + U` | Open Gump: view gumps, dress a paperdoll |
| `Esc` | Close the windows, except Shading Controls (`F3` again) |
| `F11` or `Alt + Enter` | Full screen on or off |

The [user guide](USER_GUIDE.md#windows) explains each window.

## Move the player

Directions are the map's: north is the upper right of the screen.

| Key | Action |
|-----|--------|
| `W` | North (up and right on the screen) |
| `S` | South (down and left) |
| `A` | West (up and left) |
| `D` | East (down and right) |
| Two keys together | Diagonal: `W + A` goes straight up the screen |
| Right mouse button, held | Walk toward the cursor; faster when it is 3 tiles away or more |
| `Left Shift` *, held | Run, with a drawn player |
| `PageUp` *, `PageDown` * | Raise or lower the player; a drawn body returns to the ground at its next step |

## View and cursor

| Key | Action |
|-----|--------|
| Mouse wheel, `+`, `-` | Zoom |
| `I` | Tile inspector on or off: the land and items under the cursor |
| `Ctrl + T` | Teleport mode on or off: a left click moves the player to the tile under the cursor |

## Free camera

Switch it on in F2 → Graphics → World & Input → **Free Camera Mode**. The walking keys, the right mouse button and the height keys do nothing meanwhile.

| Key | Action |
|-----|--------|
| Arrow keys | Move the camera |
| `Shift + Up`, `Shift + Down` | Raise or lower it |
| `Right Shift + W`, `S` | Tilt (pitch) |
| `Right Shift + A`, `D` | Turn (yaw) |
| `Right Shift + Q`, `E` | Roll |
| Mouse wheel | Zoom; with Perspective Camera Mode, move along the view |

## Change a key

1. Close the program.
2. Open `cache/settings/keybindings.toml` if it exists, else `assets/settings/keybindings.toml`.
3. Change the key names, for example `run = "KeyR"`. Names are those of the [Bevy `KeyCode` list](https://docs.rs/bevy/latest/bevy/input/keyboard/enum.KeyCode.html): `KeyR`, `F6`, `Digit1`, `PageUp`.
4. Start the program again.

| Setting | Default |
|-----|--------|
| `keybindings_help` | `F1` |
| `user_settings` (Options) | `F2` |
| `shader_settings` (Shading Controls) | `F3` |
| `world_scene` | `F4` |
| `effects` | `F5` |
| `increase_z`, `decrease_z` | `PageUp`, `PageDown` |
| `run` | `ShiftLeft` |
