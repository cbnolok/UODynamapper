---
name: directx12-shader-check
description: Check on this Linux machine that Direct3D 12 on Windows can compile Dynamapper's shaders - every entry point of every entry shader, translated by naga as wgpu does and compiled with FXC, Microsoft's compiler, under Wine - and find the ones FXC refuses or takes minutes over. Use after editing WGSL/WESL shaders (loops, arrays, vector components written at a computed index, workgroup barriers, texture size queries, functions called from many places), or when CI's Windows test job says a shader was refused, instead of waiting an hour for CI.
---

# Direct3D 12 shader check

On Windows, Bevy draws with Vulkan where the GPU has a Vulkan driver and with Direct3D 12 elsewhere (no Vulkan driver,
virtual machines, WARP). There, wgpu translates each shader to HLSL with naga and compiles it with **FXC**
(`d3dcompiler_47.dll`, part of Windows), unless `dxcompiler.dll`, Microsoft's newer compiler DXC, lies beside the app
(`dx12_shader_compiler` in `dynamapper/src/app.rs`) or `WGPU_DX12_COMPILER` names a compiler. The Windows packages
of releases (main and tags) carry DXC; prereleases, nightlies and your own builds use FXC. FXC refuses
some HLSL that Vulkan and Metal take, and a refused shader is a pipeline that never exists: what it draws is missing,
and wgpu reports an internal error, not a validation error.

CI's Windows test job checks the same thing on WARP (`the_platforms_compiler_takes_every_entry_shader`), an hour after a
push. This skill checks it here, with the same FXC, in **about 18 minutes** for both kinds of HLSL below (about 12 for
one): the slowest compile alone takes 9.

Run everything from the root of your checkout.

## Run it

```sh
skills/directx12-shader-check/scripts/fxc_check.sh /home/claudio/rust-target/uodynamapper-scratch/<your folder>/fxc
```

The script:

1. builds `fxcrun.exe` (`scripts/fxcrun.c`: it loads FXC and compiles `in.hlsl` as wgpu does) with clang and lld-link;
2. writes the HLSL of every entry point with the ignored test `write_the_hlsl_fxc_compiles`
   (`dynamapper/src/render/early_depth_test/tests.rs`): the shaders and defs CI's test composes, translated with the
   options wgpu's DX12 backend gives naga for FXC (shader model 5.1). It builds the dynamapper tests first, at low
   priority (`skills/shared-machine-runs`), which takes a few minutes when nothing is built;
3. compiles each entry point with FXC under Wine (`scripts/fxc_one.sh`, one compile), `FXC_JOBS` at a time (8 by
   default, at niceness 10).

The second argument picks the HLSL: `unchecked` is what the app gives FXC (Bevy makes its modules without runtime
checks), `checked` is what CI's test gives it (bounds checks and loop bounding added), `both` (the default) runs both.

| Variable | Default | Meaning |
| --- | --- | --- |
| `FXC_LIMIT` | 900 | seconds one compile may take before it counts as failed |
| `FXC_SLOW` | 60 | seconds past which a compile that succeeded is reported as slow |
| `FXC_JOBS` | 8 | compiles run at once |
| `FXC_DLL` | found in the Wine prefix | a native `d3dcompiler_47.dll` to use instead |

## Read the result

The last line counts the entry points. Exit status: 0 all compiled in time, 1 some refused or timed out, 2 a tool is
missing or the HLSL could not be written (the message says which; for the second, read `write-<mode>.log` in the work
folder).

- `REFUSED (<mode>) <shader>__<defs>__<entry>` with FXC's error lines under it: the shader file (`/` written as `_`),
  the defs joined by `+` (none between the two `__`), and the entry point. Line numbers are in that entry's
  `jobs-<mode>/<name>/in.hlsl`; search there for the function, then find the WGSL function of the same name (naga
  prefixes a module's path, as in `package_shaders_world_art_1mobile_frames_3...`).
- `TIMED OUT`: FXC took longer than `FXC_LIMIT`. On Windows that pipeline takes as long to appear, every launch.
- `SLOW`: compiled, but slowly. On 2026-12-21 (8 compiles at once) these were slow, a known defect in
  `docs/TODO.md`: art/main.wesl's `fragment` with `MOBILE_FRAMES` about 9 minutes (4 with `STATIC_PICK`, also its
  `pick_fragment`), land/main.wesl's `fragment` 1.5 to 2 minutes in every variant. A name not in that list, or one of
  them much slower, is what your change did.

A refused entry is a defect to fix in the WGSL before you push. The faults FXC has refused so far, and their fixes:

| FXC says | Cause in the WGSL | Fix that worked |
| --- | --- | --- |
| X3500 / X3511 on an array that is a struct's member | written at a computed index | fill a plain local array, return it with a count |
| X3550 then X3511 "unable to unroll loop" | a vector's component written at a computed index in a loop (`v[i] = x`) | select it in: `v = select(v, vec4(x), vec4(i) == vec4(0u, 1u, 2u, 3u))` |
| X3511 on a loop that asks a texture's size | `textureDimensions` inside the loop makes FXC unroll it | ask once before the loop, or use a constant |
| X3663 at a barrier | a value the loop's bound depends on was worked out in a branch only some lanes take | work it out where every lane runs |

FXC also inlines every function at every call. A long compile comes from a large function called from many places,
not from one loop: find it by replacing a function's body in a copy of `in.hlsl` with `return (<type>)0;` and timing
FXC on the copy (`cd` into a copy of the entry's job folder and run `WINEDEBUG=-all wine fxcrun.exe`).

## Before you start

The machine has all of it. Elsewhere, `fxc_check.sh` stops with exit 2 and names what is missing:

- `wine`, `clang` and `lld-link`, and Wine's import library `/usr/lib/wine/x86_64-windows/libkernel32.a`
  (`WINE_KERNEL32_LIB` names another);
- FXC: `D3DCompiler_47_cor3.dll`, which the .NET Desktop Runtime (x64) installs in the Wine prefix (`~/.wine`, or
  `WINEPREFIX`). Wine's own `d3dcompiler_47.dll` is not FXC. If the runtime is missing, ask the user to install it;
  do not download it yourself.

## What it does not cover

- The shaders outside `dynamapper/assets` (`lib/support/uot-gpu-compute`, mostly templates its Rust fills in), and land
  effect combinations other than the default (as CI's test). Those shaders' GPU tests check them on Windows with WARP
  (`cargo test --release -p uot-gpu-compute -- --include-ignored`); CI runs only sprite_stats', the others are ignored
  without a GPU.
- DXC, which the release packages use: CI's Windows test job runs the pipeline test a second time with it
  (`WGPU_DX12_COMPILER=dxc`, the pinned release that `just fetch-dxc` downloads). On 2026-12-22 DXC v1.10.2611 took
  every entry point of the unchecked HLSL, written for shader model 6.6, in 20 s, 8 at once, the slowest in 9 s; FXC took
  584 s. On CI's WARP the pipeline test takes 56 s through DXC, 709 s through FXC.
- What a GPU driver, or WARP, does with FXC's or DXC's output: on 2026-12-21 WARP crashed translating compute shaders
  FXC had taken, which returned before a workgroup barrier (`docs/TODO.md`).
- The register numbers wgpu's pipeline layout assigns: naga's `fake_missing_bindings` puts each bind group in a register
  space of its own, which FXC takes the same way.

## When you are done

Delete your work folder with `rm -rf` (not the Trash): each run writes the HLSL twice and a folder per entry point.
