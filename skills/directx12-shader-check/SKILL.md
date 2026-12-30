---
name: directx12-shader-check
description: Check on this Linux machine that Direct3D 12 on Windows can compile Dynamapper's shaders - every entry point of every entry shader, translated by naga as wgpu does and compiled with DXC, Microsoft's shader compiler (the Linux build of the release the Windows packages carry) - and list the ones DXC refuses or takes long over. Use after editing WGSL/WESL shaders, after a wgpu, naga or DXC update, or when CI's Windows test job says a shader was refused, instead of waiting an hour for CI. It checks the compiler only, not what a GPU driver or WARP does with the result.
---

# Direct3D 12 shader check

On Windows, Bevy draws with Vulkan where the GPU has a Vulkan driver and with Direct3D 12 elsewhere (no Vulkan driver,
virtual machines, WARP). There wgpu translates each shader to HLSL with naga and compiles it with **DXC**, Microsoft's
shader compiler: `dxcompiler.dll`, which every Windows package carries beside `dynamapper.exe` (the release the
`justfile` pins as `dxc_release`; `just fetch-dxc` downloads it). Without it Direct3D 12 is off and the app uses
Vulkan. A shader DXC refuses is a pipeline that never exists: what it draws is missing, and wgpu reports an internal
error, not a validation error.

CI's Windows test job checks the same thing on WARP (`the_platforms_compiler_takes_every_entry_shader`), an hour after a
push. This skill checks it here, with the Linux build of the same DXC release, in **under 2 minutes** once the
dynamapper tests are built (a few minutes more when they are not). It needs no GPU and no Windows.

FXC, the older compiler that comes with Windows (`d3dcompiler_47.dll`), is not used any more (dropped 2026-12-23): do
not check shaders with it, and leave the shader code shaped for it earlier as it is.

Run everything from the root of your checkout.

## When to run it

- after you edit a WGSL/WESL shader under `dynamapper/assets/shaders`, before you push;
- after a Bevy, wgpu or naga update (the HLSL naga writes changes), or after the DXC pins in the `justfile` change;
- when CI's Windows test job says a shader was refused: this shows DXC's error here, with the line it points at.

## Run it

One command, with a work folder of your own under the scratch folder (never `/tmp`, a small RAM disk):

```sh
skills/directx12-shader-check/scripts/dxc_check.sh "${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/your-folder/dxc"
```

The script:

1. downloads the Linux build of the pinned DXC (`dxc_linux_archive` in the `justfile`) into `<work>/download`, checks
   its SHA-256 against `dxc_linux_sha256`, and extracts it afresh into `<work>/dxc`. A later run with the same work
   folder reuses the download. Nothing from the archive runs but its `bin/dxc`, and only after the hash matched;
2. writes the HLSL of every entry point with the ignored test `write_the_hlsl_dxc_compiles`
   (`dynamapper/src/render/early_depth_test/tests.rs`): the shaders and defs CI's test composes, translated with the
   options wgpu's DX12 backend gives naga, for shader model 6.0 (`DXC_SHADER_MODEL` there: the lowest model of a device
   wgpu draws on with DXC). It builds the dynamapper tests first, at low priority (`skills/shared-machine-runs`);
3. compiles each entry point with DXC and the arguments wgpu gives `dxcompiler.dll`
   (`-E <entry> -T <profile> -HV 2018 -no-warnings -Ges`, in `scripts/dxc_one.sh`), `DXC_JOBS` at a time at idle
   priority (`skills/shared-machine-runs/scripts/lowprio.sh`), and times each.

The second argument picks the HLSL: `unchecked` is what the app gives DXC (Bevy makes its modules without runtime
checks), `checked` is what CI's test gives it (bounds checks and loop bounding added), `both` (the default) runs both.

| Variable | Default | Meaning |
| --- | --- | --- |
| `DXC_LIMIT` | 300 | seconds one compile may take before it counts as failed |
| `DXC_SLOW` | 20 | seconds past which a compile that succeeded is reported as slow |
| `DXC_JOBS` | 8 | compiles run at once |

## Read the result

Exit status: 0 all compiled in time, 1 some refused or timed out, 2 a tool is missing, DXC could not be downloaded or
did not have the pinned hash, or the HLSL could not be written (the message says which; for the last, read
`write-<mode>.log` in the work folder: a build error there is in the Rust code, not in a shader).

The output, in this order:

- `REFUSED (<mode>) <shader>__<defs>__<entry>`, with DXC's error lines under it, as
  `in.hlsl:1816:26: error: use of undeclared identifier 'x'`. The name is the shader file (`/` written as `_`), the
  defs joined by `+` (none between the two `__`), and the entry point. The line and column are in that entry's
  `jobs-<mode>/<name>/in.hlsl`, and `messages.txt` beside it holds DXC's whole message. Search `in.hlsl` for the
  function at that line, then find the WGSL function of the same name (naga prefixes a module's path, as in
  `package_shaders_world_art_1mobile_frames_3...`).
- `TIMED OUT (<mode>, over <DXC_LIMIT> s) <name>`: DXC took longer than `DXC_LIMIT`. On Windows that pipeline takes
  as long to appear, every launch.
- `SLOW (<mode>, <seconds> s) <name>`: compiled, but slower than `DXC_SLOW`.
- `The 5 slowest:` with their times, whatever they are.
- the last line: how many entry points DXC was given, how many it refused or timed out on, how many were slow.

On 2026-12-23 (8 compiles at once, idle priority, DXC v1.10.2611): 138 entry points in each mode, none refused, the
median 0.13 s. The slowest were art/main.wesl's `fragment` with `MOBILE_FRAMES` (9.7 s unchecked, 11.3 s checked;
about as long with `LIGHT_CLIP` added) and its `pick_fragment` with `STATIC_PICK+MOBILE_FRAMES` (8 s). The whole run
took 79 s with the tests built: 11 s to write each mode's HLSL, 42 s of compiles. A name not in that list among the
slowest, or one of them much slower, is what your change did. Times move with the machine's load (the compiles run at
idle priority), so compare large differences only.

A refused entry is a defect to fix in the WGSL before you push. To try a fix on the HLSL first, run DXC by hand in a
copy of the entry's folder, with the entry point and profile its `args.txt` names (as `fragment ps_6_0`):

```sh
cd <copy of work>/jobs-unchecked/<name>
LD_LIBRARY_PATH=<work>/dxc/lib <work>/dxc/bin/dxc -E fragment -T ps_6_0 -HV 2018 -no-warnings -Ges -Fo out.dxil in.hlsl
```

No output and exit status 0 means DXC took it; wgpu counts any text DXC prints as a refusal.

## Before you start

The script needs `curl`, `sha256sum`, `tar`, `timeout`, `cargo` and, on the first run in a work folder, access to
github.com; it stops with exit 2 and names what is missing. To move to a newer DXC, change `dxc_release`,
`dxc_archive`, `dxc_sha256`, `dxc_linux_archive` and `dxc_linux_sha256` in the `justfile` together (the names and
SHA-256 of the release's assets: `gh release view <tag> -R microsoft/DirectXShaderCompiler --json assets`), then run
this check.

## What it does not cover

- What a GPU driver, or WARP, does with DXC's output: a shader DXC takes can still crash or misdraw on a device. On
  2026-12-21 WARP crashed translating compute shaders that returned before a workgroup barrier (`docs/TODO.md`). Only
  CI's pipeline test on WARP, or a Windows machine, checks that.
- Newer shader models: on a device with one, wgpu asks naga for up to 6.9 (the highest DXC v1.10 knows), and with
  native 16-bit types it adds `-enable-16bit-types`; naga's HLSL then differs a little. 6.0 is the model whose HLSL may
  use the least.
- The Windows build of DXC: the Linux one comes from the same release and source; a defect of one platform's build
  would show only in CI.
- The shaders outside `dynamapper/assets` (`lib/support/uot-gpu-compute`, mostly templates its Rust fills in), and land
  effect combinations other than the default (as CI's test). Those shaders' GPU tests check them on Windows with WARP
  (`cargo test --release -p uot-gpu-compute -- --include-ignored`).
- The register numbers wgpu's pipeline layout assigns: naga's `fake_missing_bindings` puts each bind group in a register
  space of its own.

## When you are done

Delete your work folder with `rm -rf` (not the Trash): each run writes the HLSL and a folder per entry point.
