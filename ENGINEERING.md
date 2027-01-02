# ENGINEERING.md

What every agent needs before working here: layout, build, coding rules and where knowledge is kept. **Read it before starting any task.** For a non-trivial one, then open the note on your subject before the source: [docs/agent_notes/README.md](docs/agent_notes/README.md) says which note answers which question.

---

## Project

UODynamapper is a 2D client/dynamic map renderer for Ultima Online, emulating Classic 2D, Enhanced Classic, and Kingdom Reborn (KR-like) visuals.

**Tech Stack**: Rust, Bevy Engine v0.20.0, WESL/WGSL shaders (Bevy's `wesl` composer), wgpu.

---

## Workspace Layout

[WORKSPACE_COMPONENTS.md](docs/dev_wiki/WORKSPACE_COMPONENTS.md) lists every crate and tool. The folders to know at once:

- `dynamapper/`: the Bevy application. `src/` is split into `app`, `settings`, `content`, `world`, `input`, `render`, `ui`, `export` and `diagnostics`; shaders, runtime specs and default settings are in `assets/`.
- `lib/uocf/`: readers and writers of the original client files.
- `lib/udd-container/`, `lib/udd-assets/`, `lib/udd-conv/`: the `.uddp` container, the readers of each package, and the packers.
- `lib/ec-effects/`: the Enhanced Client's particle effects, free of any engine. `particle-sim` is the source of truth for how an effect looks; `effect-player` says what an entry of `effects_ec.uddp` plays and lays it out for the GPU.
- `lib/support/`: shared plumbing, such as texture codecs, GPU compute and GUI helpers.
- `tools/`: command-line and GUI tools. `docs/`: see [Documentation](#documentation). `skills/`: procedures for agents.

Crate name prefixes: `uocf` is the UO client files (`lib/uocf` and the tools that work on them), `udd` is UO Dynamapper data
(the converted packages, their conversion and their readers), `uot` is shared tooling with no tie to either, under
`lib/support/`. Client-file tools don't depend on `udd*` crates.

---

## Build Commands

```sh
cargo build -p dynamapper                        # debug build
cargo build --workspace                          # full workspace debug
cargo check -p <crate>                           # fast type check
cargo test --workspace                           # all tests
just build-local-workspace-release               # release (stable)
just build-local-workspace-release-nightly       # release (nightly, best optimization)
just bevy-lint                                   # Bevy-specific lints
```

**Cargo target directory**: Cargo defaults to the workspace's `target/`. See [developer setup](docs/DEVELOPER_SETUP.md#build-output) for configuring an external target directory. Scripts that locate a built binary should read `target_directory` from `cargo metadata --no-deps --format-version 1`.

**dynamapper debug build**: built for quick iteration, with no debug info and no symbol table (`[profile.dev.package.dynamapper]` in `Cargo.toml` gives the measurements). Rebuilds are about a third faster and the binary is less than half the size. Panics keep their message, file and line, but backtraces show no function names: use the `profiling` profile through the `just` recipes when you need names, for perf or for a backtrace.

**Feature unification (`lib/workspace-hack`)**: every member depends on the `workspace-hack` crate that cargo-hakari generates. It
turns on the union of the third-party features, so the workspace build, `-p dynamapper` and each tool share one copy of each
dependency instead of rebuilding it per feature set. Members name it as `workspace-hack.workspace = true`, the empty stub
on crates.io; the root `[patch.crates-io]` swaps in `lib/workspace-hack`, but only inside this workspace, so projects that
use our crates as path or git dependencies don't inherit the unified features. After adding, removing or changing a dependency or its features, run
`cargo hakari generate`; a new member also needs `cargo hakari manage-deps`. `.config/hakari.toml` lists the platforms, and the
crates kept out because only opt-in features would pull them in (tracy, GPU profiling). Because of those
excludes `cargo hakari verify` reports differences by design; the check is `cargo hakari generate --diff`. Never set
compile-time log level features (`log`/`tracing` `max_level_*`): unification would apply them to every tool.

**Do not run `cargo fmt`, `rustfmt`, or `cargo clippy` automatically.** These are privileged maintainer actions. Maintain local style manually in the lines you touch. If a validation command would implicitly reformat code, do not run it.

---

## Engineering Discipline

### Minimal changes
Modify only what is necessary. Preserve existing style, architecture, naming conventions, and formatting in lines you don't touch. Do not opportunistically refactor or clean up surrounding code. Do not remove pre-existing comments.

### No clutter
Do not leave behind debug prints, scratch functions, commented-out experiments, dead branches, or temporary code. Production code contains only code that serves the final validated behavior.

### Validation
Use the narrowest meaningful check: `cargo check -p <crate>`, a targeted test, or a type check. The checks for visual, renderer and Bevy changes are in `AGENTS.md`.

### Configuration files
Every TOML or KDL file a user or developer writes by hand (bundled settings, shader presets, conversion tables, profiles, tool configs) is read strictly: an unknown key, node or property is an error, and so is a missing required key. Use `#[serde(deny_unknown_fields)]` without `#[serde(default)]` (unless the format makes a key optional by design, then prefer `Option<T>` and say why), read TOML through `uocf::utils::config_toml::parse_strict`, and decode KDL through `uot_kdl::strict` (a `NodeSchema` names the allowed nodes and properties for the error message). Errors name the file, the line and column, the offending name and the allowed names; apps print them and exit with a non-zero code instead of panicking.

Only files an app writes itself and nobody edits (dynamapper's cache `settings/*.toml`, the udd-conv-gui config) are lenient, through `config_toml::parse_app_state`: a missing key is filled from the defaults, an unknown key is dropped and a key whose value the struct rejects (an enum variant only another build knows, a value of the wrong type) takes its default alone, each with a logged warning, and the app rewrites the file complete on its next save, so a file from another version still loads.

Dynamapper's hand-written specs under `assets/runtime_specs/` (KDL) have user copies at the same path under `cache/runtime_specs/`, read in place of the bundled file when they exist (`settings::runtime_specs::SpecFiles`): the bundled file is required, the copy is strict too, and a copy that does not read leaves the bundled file in force with a warning in the log and in game; whatever writes the copy (the paperdoll menu) reads it again first and leaves an invalid one as it is. Use `SpecFiles` for every runtime spec rather than reading `assets/runtime_specs/` directly.

### Dynamapper rendering and UI

- Preserve logical map and object coordinates, raw height, tile heights and movement flags separately from visual offsets, relief and depth ordering. Rendering must not replace world data needed for future movement and surface selection.
- Keep primary actions configurable through the keybindings settings rather than hardcoding keys.
- Schedule egui drawing systems in `EguiPrimaryContextPass`. Internal Bevy plugins follow the `TrackedPlugin` and build-logging convention; register third-party plugins as such.
- Avoid mutably accessing materials in hot paths just to read them: mutation triggers re-extraction and rebinding.
- Keep Rust material uniform bindings and shader declarations in agreement. When changing a uniform, update its Rust definition, populated value and shader declaration together.
- Use the logging facade for diagnostics rather than printing from the application.
- Desired chunk targets, resident rendered chunks and data that is ready on the GPU are three different states. Collection, lights and picking must each use the right one; an export waits for the GPU's.
- A cache keeps its image and slot identity, generation, staging, upload and readiness coherent through resizing and eviction. A late upload must not land in a slot given to something else.
- The terrain cursor's CPU copy of the liquid banks (`bank_vertex`, `render/picking/terrain_cursor.rs`) follows `land/liquid_bank.wesl`: change both together.
- Keep the edits of the preset slot being left before switching to another.
- Packages hold both BC1 and BC7 pages, and RGBA: don't design a path for BC7 alone.

There are three shading modes and four render styles: Classic, Enhanced, KR-like and UOD-Painterly. KR-like and UOD-Painterly share a shading mode but have separate presets. [STYLE_RULES.md](docs/dev_wiki/rendering/STYLE_RULES.md) lists the rules each style follows, with their sources, code and guards: check it first.

A land id that the selected source lacks is drawn from the other sources: Enhanced and Kingdom Reborn stand in for each other, then Classic (its texmap, else its land art). Only an id that no source has gets the magenta and black checker. Classic never borrows Enhanced or Kingdom Reborn land. See the [fallback chain](docs/dev_wiki/rendering/LAND_TEXTURES_AND_TRANSITIONS.md#fallback-chain) for the rule and the transition constraints.

The original clients' files and executables decide what Enhanced data means: file names do not give a texture its role ([evidence](docs/dev_wiki/rendering/EC_WORLD_SPACE_UV_EVIDENCE_MAP.md)). Package layouts are in [UDDP_FORMATS.md](docs/dev_wiki/UDDP_FORMATS.md).

### Shell scripts
Standalone shell scripts are POSIX sh (`#!/bin/sh`, no bashisms: no `[[ ]]`, arrays, `BASH_SOURCE` or `pipefail`), so they behave the same whether run directly or as `sh`, `dash`, `bash` or `zsh` followed by the script path. Find the script's own folder with `$(dirname "$0")`, quote every expansion, and call `python3`, not `python`. `just check-shell` (run in CI) checks them with `shellcheck -s sh`. Justfile recipes are exempt: just runs them with bash.

### Git
Do not revert, reformat, or absorb pre-existing uncommitted user changes unless directly required. Stage only files relevant to the completed work. Never use `git reset --hard`, `git clean`, force pushes, or history rewrites unless explicitly instructed.

---

## Documentation

Every page belongs to one of two tiers. Know which reader you write for, and don't mix them.

### For people

`README.md`, `docs/*.md` (but `TODO.md`), `docs/dev_wiki/*.md`, and the README of each tool and crate.

- Clear, complete and concise: what the thing does today and how to use it, for a reader who was not there. No session history, no dates of changes, no measurements that only matter to us.
- No links to agent notes; [docs/README.md](docs/README.md) names the agent folders once, for maintainers.
- A new or changed feature is documented there in the same phase that builds it.

### For agents

`AGENTS.md`, this file, `skills/`, `docs/agent_notes/`, `docs/dev_wiki/rendering/`, `docs/client_research/`, `docs/protocol/`, `docs/TODO.md`.

- Write down only what costs time to find out again: couplings between crates, traps, why a design is as it is, what was tried and failed, what a client does. The test: *"would this have saved me an hour at the start of the session?"* Nothing about the session itself, and nothing the code already says.
- One note owns each subject. Update that note instead of adding another; add one only for a subject without an owner.
- When a study is decided, cut its note to the decision, the reasons, the dead ends with their figures, and how to reproduce it.
- Delete what turned false, in the commit that made it so. A note may be wrong: where it and the code disagree, the code decides, and the note is corrected.
- Keep the index, [docs/agent_notes/README.md](docs/agent_notes/README.md), current: one line per note, with the question it answers.
- `docs/TODO.md` holds only what is open, an item in one to three lines. What is done leaves it, and its history goes to the note of its subject.
- Ghidra scripts stay with the study that used them, in `docs/client_research/`: the Ghidra project is not shared. Name the client's version beside a hard address.
- A procedure that will be needed again becomes a skill, with its scripts.
