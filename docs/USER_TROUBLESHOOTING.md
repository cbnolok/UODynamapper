# User Troubleshooting Guide

Find your symptom, or go to [Reporting a bug](#reporting-a-bug). To read the program's messages, start it from a terminal. On Windows, an error that stops it also shows in a box.

## First start

### The program stops: a map or a package cannot be found

- **Message**: `No map can be opened: none of map0.uddp to map5.uddp in the package folder ...`, or `tilemeta.uddp is required`, or `tex_land_cc.uddp is required`.
- **Cause**: The packages are not built yet, or the program looks in another folder. The message names the folder. The default is `uddp/` inside the folder the program is started in.
- **Fix**: Build the packages with [Quick Convert](../tools/udd-conv-gui/README.md#quick-convert), start the program from its own folder, or set `udd_path` to the full path of your packages ([where](USER_GUIDE.md#settings-and-files)).

### A package version is not supported

- **Message**: `package version N is not supported; repack with the current udd-cli`.
- **Impact**: The program stops, or goes on without what that package gives.
- **Fix**: Another release made the package. Build it again with the converter of the same release as the program.

### The program stops: a settings file cannot be read

- **Cause**: A file under `assets/` has a mistake, or comes from another release. The message names the file and the line.
- **Fix**: Correct that line, or put back the file from the release archive.

### Art or land comes from another client than the one chosen

- **Cause**: The package of that source is missing: `tex_art_ec.uddp` and `tex_land_ec.uddp` for Enhanced, `tex_art_cc.uddp` for Classic art. Another source is drawn in its place.
- **Fix**: Convert that client's textures, then restart.

### Things are missing for a while, with "Compiling shaders" at the bottom right

- **Cause**: The graphics driver is preparing the drawing programs. This is longest at the first start and after a driver update.
- **Fix**: Wait until the box is gone.

### "Gump art is disabled"

- **Fix**: Set `load_gumps = true` in `runtime_assets.toml` ([where](USER_GUIDE.md#settings-and-files)) and restart.

### A setting made something unusable

- **Fix**: Close the program and delete the `cache/settings/` folder beside `assets/`. Every setting goes [back to its default](USER_GUIDE.md#back-to-the-defaults).

## Systems

### "Too many open files" (Linux)

- **Message**: `Failed to create asset file watcher for path ...`, with `Too many open files`.
- **Impact**: None for normal use. Only the reloading of files changed while the program runs is off.
- **Fix**: Raise the system's limit until the next restart of the computer:
  ```sh
  sudo sysctl fs.inotify.max_user_instances=256
  ```
  To keep it, write it to a file as well:
  ```sh
  echo 'fs.inotify.max_user_instances=256' | sudo tee /etc/sysctl.d/60-inotify.conf
  ```

### DirectX 12 or the GPU is not available (Windows)

- **Cause**: The program uses Vulkan when the GPU has a Vulkan driver. It uses DirectX 12 when there is none, or when the
  environment variable `WGPU_BACKEND` is `dx12`. DirectX 12 needs Microsoft's shader compiler, `dxcompiler.dll`, beside
  `dynamapper.exe`, and a GPU driver with shader model 6.0 or newer.
- **Impact**: If you asked for DirectX 12 and it is not available, the program says why and uses Vulkan. If no GPU can be
  used at all, it says why and stops.
- **Fix**: Update the GPU driver, put back `dxcompiler.dll` from the release archive, or unset `WGPU_BACKEND`.
- **The tools**: They need `dxcompiler.dll` for DirectX 12 too, in the `bin/` folder of the tools archive. Without it
  they use Vulkan.

## Reporting a bug

Open an issue on [GitHub](https://github.com/cbnolok/UODynamapper/issues). No feature requests for now. Give:

1. Your operating system (Windows, Linux or macOS).
2. Your GPU model, such as NVIDIA RTX 3060.
3. The release you downloaded, or the commit you built.
4. What you did, and where: the coordinates at the top left, and the map.
5. The text of the error box, or what the terminal shows. The program writes no log file, so copy it from there.
