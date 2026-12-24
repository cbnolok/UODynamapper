# Engine upgrade gotchas: Bevy, WESL, egui

What a Bevy, bevy_egui or egui update breaks here without a compile error, and the engine behaviour our render code
depends on. Today: Bevy 0.20, bevy_egui 0.43, egui and eframe 0.36, wgpu and naga 30, WESL 0.6.

## After an update, run these

| Check | Why |
|---|---|
| `cargo tree -p dynamapper -i bevy` prints one `bevy vX` | A plugin left behind (bevy_egui) pulls in a second Bevy. The symptom is a flood of false errors: `... is not a Resource`, `ScheduleLabel is not satisfied`, `expected Entity, found a different Entity`. |
| `just check-dep-alignment` (also in CI) | egui, eframe and the other shared crates stay on the version Bevy and bevy_egui use. |
| `cargo test --workspace` | `cargo check` does not see `#[cfg(test)]` code. |
| `cargo check -p dynamapper --features gpu-profiling` | The default features leave `diagnostics/gpu_profiling.rs` out. |
| Run the app and search its log for `failed to create shader module` and `failed to process shader` | Cargo never validates a shader. |
| The [directx12-shader-check skill](../../skills/directx12-shader-check/SKILL.md) | Compiles every entry point with Microsoft's compiler, without the app. |
| `land_mesh_key` (`render/terrain/style_pipelines.rs`) against `specialize_material_meshes` in bevy_pbr's `material.rs` | It repeats how Bevy makes the land's pipeline key. If they differ, the styles' land pipelines are no longer compiled ahead of a style switch. |

A shader edit needs no rebuild: shaders are read from `assets/` at run time. `tools/uot-shader-probe` composes and
compiles one without the app.

## There is no render graph

Since Bevy 0.19 a render pass is a system in the `Core3d` schedule, which runs once a camera. It takes its view from
`ViewQuery` and its encoder from `RenderContext`, and is ordered against the other systems, for example
`.in_set(Core3dSystems::PostProcess).after(tonemapping)`. The order between Bevy's own sets is weak (`chain_weak`):
state the order you need with `.before` and `.after`, which are strict.

## Shaders are WESL

- **The extension picks the pipeline.** A `.wgsl` file goes to wgpu as it is, with no imports and no shader defs.
  Whatever imports or is imported must be `.wesl`, and so must its path in Rust.
- **Import with `import package::shaders::a::b::{x, y};`**, where `package::` is the asset root. Bevy does not load
  `super::` imports as dependencies. Imports come before any declaration: when a file fails to parse, Bevy reports no
  imports at all.
- **A module without an entry point compiles to nothing,** and its imports are never checked. A test of a library module
  needs a small entry point that calls it (`land_sampling_shader_composes`, `render/assets/land.rs`).
- **Add data to a shared uniform struct as whole `vec4` slots,** on the Rust side too. A struct that ended with a scalar
  and a `vec3` failed at run time under the shader composer of older Bevy versions, with an error that blamed an
  unrelated function call. It has not been tried again under WESL.

## Bevy behaviour our code relies on

- **Sorted phases keep old batch ranges.** `Transparent3d` keeps its items from frame to frame, and batching writes the
  range and the indirect index only into each batch's first item. A pass that draws phase items itself must walk them as
  `SortedRenderPhase::render_range` does (`drawn_batches`, `render/statics/transparent_order.rs`). Drawing every item
  with a non-empty range redrew light sprites hundreds of times a frame and once read past the end of the indirect
  buffer, which wgpu refuses (2026-11-16).
- **`#[derive(ExtractResource)]` and `#[derive(ExtractComponent)]` need `#[extract_app(bevy::render::RenderApp)]`.**
- **The world camera is not HDR, so Bevy never tonemaps it.** Every `Camera3d` gets the default `Tonemapping`,
  `TonyMcMapface`, but the pass returns at once for a camera that is not HDR. Our shaders tonemap themselves. Making the
  camera HDR would tonemap twice.

## Before moving egui to 0.37

egui and eframe were on 0.37 for six days and went back to 0.36 (1f177cad, 2026-10-31), because bevy_egui needs 0.36 and
the app and the tools must share one egui. When it moves again:

- **`clipboard` and `links` become opt-in features of eframe.** Without them the build passes, and copy, paste and links
  silently stop working. `links` stays off by the maintainer's choice.
- `Id::new` becomes `Id::unique` (the same hash), and `show_inside` becomes `show`.
- Id salts need `Hash + Debug`.
