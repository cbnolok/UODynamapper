# Credits and references

## UO files

- The [Heptazane wiki](https://uo.stratics.com/heptazane/fileformats.shtml#3.8)
- The author's earlier C++ libraries and tools: uocf and uopp (mainly written for Leviathan), UO ETE (Enhanced Tileart Editor), UO EMC (Enhanced Map Converter), huesmul2uop.
- ClassicUO: "zlib_bwt" codec, season tables.
- ManawydanMapConverter: KR facet format.
- [Kons' wiki](https://code.google.com/archive/p/kprojects/wikis): many EC file formats.
- Stefanomerotta's proof of concept [UO Client](https://github.com/stefanomerotta/UOClient/) for initial guidance on animated land textures shaders.
- UOFiddler: audio, fonts.
- The spells' effects (`dynamapper/assets/runtime_specs/effects/Spells.kdl`), written by hand: the items from the scripts of the Sphere server, [Scripts-X](https://github.com/Sphereserver/Scripts-X) (Apache-2.0, commit 64395b12), the speed of the flights from the server, [Source-X](https://github.com/Sphereserver/Source-X) (Apache-2.0, commit 5e83b838), the ids, the names and most of the targets from the Enhanced Client's `abilities.csv`, the effects from the names in its effect definitions.

## Shipped with the Windows releases

- [DirectX Shader Compiler](https://github.com/microsoft/DirectXShaderCompiler) (DXC), Microsoft: the release the justfile pins (`dxc_release`), whose `dxcompiler.dll` the Windows packages of releases carry beside the app and the tool launchers. Microsoft Software License Terms, with the LLVM and MIT notices of its parts, in each package's `docs/dxc/`.

## Algorithms

References, or sources of a translation to Rust that has been optimized further.

- BC7 codec: [basis-universal implementation](https://github.com/BinomialLLC/basis_universal/tree/master/transcoder)
- GPU BC1/BC7 encoding (mobile frames, atlas pages): [hasenbanck/block_compression](https://github.com/hasenbanck/block_compression) 0.11.0, a WGSL port of the kernels of Intel's [ISPC Texture Compressor](https://github.com/GameTechDev/ISPCTextureCompressor).
  - Licence: MIT, both. Copyright (c) 2025 Nils Hasenbanck; Copyright (c) 2016-2024 Intel Corporation.
  - Its BC7 and BC1 kernels are copied, with their licence notice, into `lib/support/uot-gpu-compute/shaders/block_encode/`. Changed in `bc7.wgsl`: the modes a profile runs are per-profile constants. Added in `bc1.wgsl`: BC1 punch-through alpha.
  - The crate itself is a dev-dependency: the copies are checked against it.
- RDO implementation: [richgel999/bc7enc_rdo](https://github.com/richgel999/bc7enc_rdo) and [richgel999/bc7enc_rdo_devel](https://github.com/richgel999/bc7enc_rdo_devel/blob/master/bc7enc.cpp#L3711)
- Upscalers:
  - NEDI: [Python implementation](https://github.com/Kirstihly/Edge-Directed_Interpolation)
  - Kopf-Lischinski Depixelizer: [Python implementation](https://github.com/vvanirudh/Pixel-Art/tree/master)
  - AMD FidelityFX 1.1 (EASU and RCAS passes): [Official C implementation](https://github.com/GPUOpen-Effects/FidelityFX-FSR).
  - xBRZ: [Rust crate](https://docs.rs/xbrz-rs/latest/xbrz/)
  - Super-xBR: [hansonw/super-xbr](https://github.com/hansonw/super-xbr)
  - ScaleFX: [Themaister/slang-shaders ScaleFX](https://github.com/Themaister/slang-shaders/tree/master/scalefx)
  - Deblur: [guest(r) `deblur.glsl`](https://github.com/libretro/glsl-shaders/blob/master/deblur/shaders/deblur.glsl)
  - OmniScale: [Themaister/slang-shaders OmniScale](https://github.com/Themaister/slang-shaders/tree/master/omniscale)
  - Jinc2: local Hyllian [GLSL passes](https://github.com/mrgriscom/emu/blob/master/configs/retroarch/shaders/shaders_glsl/windowed/shaders/) and [RiskyJumps revised Jinc2 shaders](https://forums.libretro.com/t/jinc-2-fixes/21146)
  - Cheap Upscaling Triangulation (CUT): [Swordfish90/cheap-upscaling-triangulation](https://github.com/Swordfish90/cheap-upscaling-triangulation)
  - lqx: [PixelScalerWin repo](https://github.com/daelsepara/PixelScalerWin) and [Libretro implementation](https://github.com/libretro/RetroArch/blob/master/gfx/video_filters/lq2x.c)
  - hqx: [C++ implementation](https://github.com/brunexgeek/hqx)
  - epx: [PixelScalerWin repo](https://github.com/daelsepara/PixelScalerWin) and [Libretro implementation](https://github.com/libretro/RetroArch/blob/master/gfx/video_filters/epx.c)
  - 2xSaI, Super2xSaI, and SuperEagle (SAI variants): [PixelScalerWin repo](https://github.com/daelsepara/PixelScalerWin) and [Libretro implementations folder](https://github.com/libretro/RetroArch/blob/master/gfx/video_filters/)
  - MMPX-style: [Rust crate](https://crates.io/crates/mmpx).
- Frame interpolation: RIFE (Huang et al., "Real-Time Intermediate Flow Estimation for Video Frame Interpolation", ECCV 2022), ported to wgpu compute shaders from [hzwer/Practical-RIFE](https://github.com/hzwer/Practical-RIFE) (MIT). Weights: v4.25 from the Practical-RIFE model list, stored as fp16.
- Super-resolution: SPAN (Wan et al., "Swift Parameter-free Attention Network for Efficient Super-Resolution", CVPR 2024 NTIRE workshop), ported to wgpu compute shaders from [hongyuanyu/SPAN](https://github.com/hongyuanyu/SPAN) (Apache-2.0). Weights: 4xmssim_span_pretrain by Philip Hofmann, [Phips/4xSPAN_pretrains](https://huggingface.co/Phips/4xSPAN_pretrains) (CC-BY-4.0), each Conv3XC folded into its single 3x3 convolution and stored as fp16.
- Models for the light of creature frames, run offline by the scripts in `skills/creature-light-models/kit`; no weights are shipped. [LICENCES.md](skills/creature-light-models/kit/LICENCES.md) lists every model with its licence. Code copied into the kit:
  - Depth Anything 3: the parts the network needs, from [ByteDance-Seed/Depth-Anything-3](https://github.com/ByteDance-Seed/Depth-Anything-3) (Apache-2.0), with parts of Meta's DINOv2 (Apache-2.0).
  - RIFE: the network in PyTorch, from [hzwer/Practical-RIFE](https://github.com/hzwer/Practical-RIFE) (MIT).
  - SuperMat: its UNet, from [hyj542682306/SuperMat](https://github.com/hyj542682306/SuperMat) (MIT), and StableNormal's ControlNet, from [Stable-X/yoso-normal-v1-8-1](https://huggingface.co/Stable-X/yoso-normal-v1-8-1) (Apache-2.0, imports changed), both after [diffusers](https://github.com/huggingface/diffusers) (Apache-2.0).
