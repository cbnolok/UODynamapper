# First-time developer setup

To use the program without building it, follow the [quick start](../README.md#quick-start).

## Build and run

Run these from the repository root.

1. **Install Rust**, the current stable toolchain, with [rustup](https://rustup.rs), and the platform's C toolchain: Visual Studio Build Tools on Windows, the Xcode command line tools on macOS.

   On Linux, install the libraries and a linker too. For Debian and Ubuntu:

   ```sh
   sudo apt-get install libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev pkg-config clang mold
   ```

2. **On Linux, choose the linker.** The [Cargo configuration](../.cargo/config.toml) links with `clang` and [wild](https://github.com/davidlattimore/wild). If you don't have wild, use mold, as the release workflow's tests do:

   ```sh
   export RUSTFLAGS="-C force-frame-pointers=yes -C link-arg=-fuse-ld=mold"
   ```

3. **Build** the renderer and the converter:

   ```sh
   cargo build --locked -p dynamapper -p udd-conv-gui
   ```

4. **Make the packages** with `cargo run --locked -p udd-conv-gui`, as in the [quick start](../README.md#quick-start). Put them outside the checkout, for example in `/path/to/uddp`.

5. **Name that folder** in a copy of the settings, which git ignores. Copy `dynamapper/assets/settings/runtime_assets.toml` to `dynamapper/cache/settings/` and set `udd_path` in the copy.

6. **Run** it:

   ```sh
   cargo run --locked -p dynamapper
   ```

The [release workflow](../.github/workflows/release.yml) has the exact dependencies of every platform. [Settings and files](USER_GUIDE.md#settings-and-files) explains `assets/` and `cache/`.

## Build output

Cargo defaults to `target/` at the workspace root. To put UODynamapper's output in your home directory, set this in the shell you use for this workspace.

```sh
export CARGO_TARGET_DIR="$HOME/rust-target/uodynamapper"
```

In PowerShell, use `$env:CARGO_TARGET_DIR = Join-Path $HOME 'rust-target/uodynamapper'`.

The global `~/.cargo/config.toml` file accepts a fixed `build.target-dir` for all workspaces. Cargo has no project-name template for this setting and treats `$HOME` and `~` as literal text in TOML. For a separate directory named after each project, set `CARGO_TARGET_DIR` in that project's environment. [Cargo configuration](https://doc.rust-lang.org/cargo/reference/config.html#buildtarget-dir)

To centralize just the intermediate build files, set `build-dir` under `[build]` in `~/.cargo/config.toml`. With Cargo's default home location, the following puts them under `~/rust-target` in directories keyed by workspace path. Finished artifacts still go to the project's `target/` unless you configure `target-dir` separately. [Cargo build cache](https://doc.rust-lang.org/cargo/reference/build-cache.html)

```toml
[build]
build-dir = "{cargo-cache-home}/../rust-target/{workspace-path-hash}"
```

## Release and profiling builds

Install [just](https://github.com/casey/just); `just --list` shows every recipe. These build and run one program with the flags of the matching build. What follows the program's name goes to the program, with no `--` before it:

```sh
just run-bin-release udd-cli --help
just run-bin-release-nightly udd-cli --help
just run-bin-profile dynamapper
just run-bin-profile-nightly dynamapper
```

`just build-local-workspace-release` builds everything. The nightly recipes need the nightly toolchain with its `rust-src` component.

## Convert from a script

`scripts/uddconv/uddconv.py` runs `udd-cli` through `just run-bin-release`:

```sh
python3 scripts/uddconv/uddconv.py all --ccdir "/path/to/Classic" --ecdir "/path/to/Enhanced" --output-dir /path/to/uddp
```

`animations`, `gumps`, `ec-gumps` and `maps-statics` in place of `all` build one part. Each has its own `--help`. The [asset pipeline](dev_wiki/ASSET_PIPELINE.md) explains the packages and the single commands.

The shell wrappers in `scripts/uddconv/` also accept `UO_CC_CLIENT_DIR`, `UO_EC_CLIENT_DIR`, and `UDD_PACKAGE_DIR` as defaults. Command-line paths take precedence.

## Check a change

| Command | Checks |
|---|---|
| `cargo check -p <crate>` | one crate, quickly |
| `cargo test --workspace` | every test |
| `just bevy-lint` | the Bevy rules, for `dynamapper` (needs `bevy lint install main`, from the Bevy CLI) |
| `just check-shell` | the shell scripts (needs `shellcheck`) |
| `just check-dep-alignment` | that dependencies match the versions Bevy uses |

Do not run `cargo fmt` or `clippy` over the code: the maintainer does.

## Measure the renderer

- **GPU:** build `dynamapper` with `--features gpu-profiling` and press `F10`. It writes `gpu_profile_<time>.json`, a Chrome trace, to the working directory.
- **CPU:** set `DYNAMAPPER_SPAN_TRACE=<file>` to record what each frame spends its time on. Build with `--features span_trace` to see every Bevy system in it.
- **In the console:** `[diagnostics]` in `world_rendering.toml` prints GPU pass times, system times and the state of the loaded world every few seconds. Turn on `dump_to_console` and the parts you want.
- **Repeatable timings and captures:** use the [renderer-profiling skill](../skills/renderer-profiling/SKILL.md) and the [control scripts](../scripts/dev-helpers/renderer/README.md).

## Read next

- [Engineering guide](../ENGINEERING.md): the workspace's layout and its coding rules.
- [Workspace components](dev_wiki/WORKSPACE_COMPONENTS.md): what each crate does.
- [Every page](README.md) of the documentation.
