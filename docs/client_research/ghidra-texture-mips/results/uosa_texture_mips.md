# Enhanced Client: terrain texture mip levels

Program: `UOSA.exe` 4.0.102.3 (PE version resource), SHA-256
`5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50`. Every address below is in that build.

Read in Ghidra only; the client was never executed. **Verified** means read in the x86 disassembly, with register
and stack arguments checked at the call site. **Inference** means reasoned from the Gamebryo 2.6 source or the D3D9
defaults, and not seen in this binary.

## Answer

- **The terrain textures get one level and no mips** (verified). The texture is created with
  `IDirect3DDevice9::CreateTexture(w, h, 1, 0, fmt, D3DPOOL_MANAGED, ...)`: Levels 1, Usage 0 (no
  `D3DUSAGE_AUTOGENMIPMAP`), Pool MANAGED. No D3DX function creates it, and nothing calls
  `GenerateMipSubLevels` or `D3DXFilterTexture`.
- **The terrain draw samples bilinear with MIPFILTER NONE** (verified): MINFILTER LINEAR, MAGFILTER LINEAR,
  MIPFILTER NONE. Since the textures have no mips, there are none to use either way. MIPMAPLODBIAS and MAXMIPLEVEL
  are never set, so they keep the D3D defaults of 0 (inference from the D3D9 defaults).
- **There is no texture quality option** (verified): no user setting or XML option names texture quality, mips or
  anisotropy. The engine's mip skip level has a setter, but no proven caller, and it cannot drop the only level
  anyway.
- **Faithfulness:** a land atlas with mip levels differs from the client, which minifies a single bilinear level
  and aliases. Adding mips changes the look at zoomed-out views: smoother and blurrier than the original.

## 1. Creation

The chain from the terrain layer to the D3D texture:

```
UOTerrain::LoadTerrainLayerTexture        0x004613b0
  UOTerrain::MakeWorldArtTextureLocation  0x004603f0   (called at 0x00461402)
  texture request through [0x00e37224]+0xa8, vtable +4
UOTextureFactory::Create                  0x004cce20   (calls the ctor at 0x004cce48)
  UOTextureData::UOTextureData            0x004ccc80
    NiSourceTexture::Create               0x0068a8b0   (called at 0x004ccd1b)
NiDX9SourceTextureData::Create            0x00770b90
  converter vtable +0x14 (ConvertPixelData) at 0x007710b3
  NiDX9SourceTextureData::CreateD3DTexture 0x00771190 (called at 0x007710c5)
    IDirect3DDevice9::CreateTexture       CALL [ECX+0x5c]
```

The steps (all verified unless marked):

- **Format preferences.** `UOTextureData::UOTextureData` builds the preferences `{PixelLayout 6 = PIX_DEFAULT,
  AlphaFormat 3 = ALPHA_DEFAULT, MipMapped 0 = NO}`. It passes them to `NiSourceTexture::Create` with the
  load-direct hint `byte [0x00e31e9b]` (pushed at 0x004ccd06).
  - `TextureManager::LoadTextureDirect` 0x0058d600 also builds a `UOTextureData`, at 0x0058d81b.
  - The other `NiSourceTexture::Create` callers use the engine's default preferences at 0x00dde184,
    `{6, 3, 2 = MIP_DEFAULT}`. They include `UOTerrain::BuildTerrainCoverage` 0x00461060 (at 0x00461385),
    `UOXml::ParseTextures`, `ParticleSystemManager::LoadTexture` and `UITexture_CreateSourceTexture`.
- **The mip flag.** `NiDX9SourceTextureData::Create` sets `m_bMipmap` (+0x65) to `mip == YES || (mip == DEFAULT &&
  ms_bMipmapByDefault)`. `ms_bMipmapByDefault` is `byte [0x00e31ea3]`, read at 0x00770fe0 and 0x00774f85, and
  **never written**. It is 0 in the image, as the Gamebryo 2.6 source's `NiTexture::ms_bMipmapByDefault = false`.
  So the terrain path (NO) and the default path (DEFAULT) both give `m_bMipmap = false`.
- **The converter.** `NiDevImageConverter::ConvertPixelData` 0x00694700 is vtable 0x00cc0c60 +0x14. It calls
  `GenerateMipmapLevels` 0x00695590 only if all of the following hold (the gate is at 0x00694832-0x00694891):
  - the `bMipmap` argument is set;
  - the source has at most one level (`[EBP+0x60] <= 1`);
  - both sides are powers of two (`[EBP+0x54]`, `[EBP+0x58]`);
  - the destination format is 0, 1, 8 or 9.

  With `m_bMipmap = false`, nothing generates mips. The format numbers 0, 1, 8 and 9 are RGB, RGBA, BUMP and
  BUMPLUMA, per the 2.6 source's condition (inference). So a DXT destination would get no generated mips even with
  the flag set.
- **The D3D texture.** `CreateD3DTexture` calls `CreateTexture` through `[ECX+0x5c]` with:
  - Levels = the pixel data's levels − `ms_uiSkipLevels` (word `[0x00e320fc]`, read at 0x007711f2);
  - Usage 0;
  - Pool 1 = `D3DPOOL_MANAGED`;
  - the format from 0x007789c0.

  The pixel data has one level: the converter made none, and the DDS files carry one (mipMapCount 0 in
  Texture.uop, LegacyTexture.uop and TerrainTexture.uop, measured before this study).
- **The D3DX path is dead.** `NiDX9SourceTextureData::LoadTextureFile` 0x00771af0 would call the non-Ex
  `D3DXCreateTextureFromFileInMemory` (at 0x00771c8d), which builds a full mip chain. It runs only when the
  load-direct hint is set. The hint `byte [0x00e31e9b]` has 14 reads and **no write**, so it stays 0.
- **The other D3DX imports.**
  - `D3DXCreateTextureFromFileInMemoryEx` is called once, at 0x00aecd2e in 0x00aecc3d, with MipLevels 1 and Pool
    SCRATCH. That function has no references.
  - `D3DXCreateTexture` has no call site.
- **The skip level.** `ms_uiSkipLevels` 0x00e320fc is written only at 0x00757ee4. That code is the
  `NiDX9Renderer` vtable 0x00cd4c48 slot +0xa4 (`SetMipmapSkipLevel`; the getter is +0xa8 = 0x00757ef0). The 132
  call sites through slot +0xa4 were scanned, and none was proven to target the renderer. Even if one did,
  `CreateD3DTexture` clamps the skip to levels − 1 (0x007711ff-0x00771209), which is 0 for a one-level texture.
- **`MipmapLevels` and `m_uiMipmapLevels`** are Gamebryo object-viewer and debug strings. Neither feeds texture
  creation.

## 2. Sampling

- **The terrain map's filter.** `LoadTerrainLayerTexture` sets the map flags to `(f & 0xf1ff) | 0x3100` at
  0x00461590-0x0046159c. That is filter 1 = BILERP (bits 8-11) and clamp 3 = WRAP_S_WRAP_T (bits 12-13).
- **The sampler states.** The terrain layer binds each stage through `BindShaderMapToTextureStage` 0x0058dfc0,
  which calls `NiD3DTextureStage::SetFilterMode` 0x0074d530. `SetFilterMode` reads a 12-byte entry per mode from
  the table at 0x00e16648: MIN at +0, MAG at +4, MIP at +8.
- **The table.** `NiDX9Renderer::InitializeDeviceCaps` 0x00756990 fills it (its first write is at 0x00756b7c).
  BILERP = MIN 2 LINEAR, MAG 2 LINEAR, **MIP 0 NONE**. No filter mode in the table is anisotropic.
- **The no-mip override.**
  - `PrepareTextureForRendering` 0x00779820 returns `bMipmap = word [+0x60] > 1` (0x0077994a). That is false for
    these textures.
  - `ApplyTexture` 0x0074d9f0 calls `ModifyFilterMode` 0x0074d5d0 at 0x0074dace.
  - `ModifyFilterMode` reads the D3DSAMP map (`[0x00da8670]` = 7 MIPFILTER, at 0x0074d5d9) and sets
    `SetSamplerState(stage, D3DSAMP_MIPFILTER, D3DTEXF_NONE)` when the texture has no mips.

  So MIPFILTER is NONE twice over: from the BILERP table and from the override.
- **Unset states.** The map entries for MIPMAPLODBIAS (0x00da8674), MAXMIPLEVEL (0x00da8678) and MAXANISOTROPY
  (0x00da867c) have no references, so the renderer never sets them. They keep the D3D defaults of 0, 0 and 1
  (inference). SRGBTEXTURE is set to 0.

## 3. Quality option

- **User settings keys** (0x00ca46a8 and on): fullScreen, showWindowFrame, showShadows, enableVSync,
  useFullScreen, displayFoliage, viewportSize, viewportPos, gamma, particleLOD, particleFilter, framerateMax.
- **XML option names** (0x00ca3280 and on): Graphics, Particles (filter, lod), Shadows, VSync, Gamma, Framerate,
  Art.
- None of them names texture quality, mips, filtering or anisotropy (verified).
- The string `quality` (0x00c9d104) is stored into 0x00e33480 by 0x00c0c910. Its consumer was not traced; it
  sits outside the texture path above.

## 4. Other textures

The world-art (Texture.uop), legacy (LegacyTexture.uop), TerrainTexture and tileart textures all go through
`UOTextureFactory` → `UOTextureData` with MipMapped NO, so they have one level too (verified for the factory and
the ctor). The particle, UI and XML textures use MIP_DEFAULT, which resolves to no mips (verified). They also
sample without mips: the same `ApplyTexture` override applies to every stage. The sprite batch's BILERP or
NEAREST filter is documented in `../ghidra-kr-atmosphere/results/uokr_atmosphere.md`.

## Open questions

- No caller of `SetMipmapSkipLevel` was proven. This is moot for one-level textures.
- The consumer of the `quality` string at 0x00e33480 was not traced.
- The undefined code at 0x00777375-0x007773cc reads the filter table. It is probably the fragment-shader filter
  lookup for effects (inference); it is not on the terrain path.

## Reproduction

The probe scripts are in `..` (see `../README.md`). The probe outputs used for this file are `uosa_sites.txt`,
`uosa_refs1.txt` to `uosa_refs4.txt`, `uosa_ptr1.txt` and `uosa_ptr2.txt`, in
`/home/claudio/rust-target/uodynamapper-scratch/texture-mips/`.
