# Kingdom Reborn: terrain texture mip levels

Program: `UOKR.exe` 2.58.0.6 (PE version resource; the folder's `buildinfo.txt` says 2.53.0.2, which is stale),
SHA-256 `1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43`. Every address below is in that build.

Read in Ghidra only; the client was never executed. **Verified** means read in the x86 disassembly, with register
and stack arguments checked at the call site. **Inference** means reasoned from the Gamebryo 2.6 source or the D3D9
defaults, and not seen in this binary.

## Answer

The answer is the same as the Enhanced Client's ([uosa_texture_mips.md](uosa_texture_mips.md)); the code is the
same Gamebryo build, at different addresses.

- **The terrain textures get one level and no mips** (verified). The texture is created with
  `IDirect3DDevice9::CreateTexture(w, h, 1, 0, fmt, D3DPOOL_MANAGED, &tex, NULL)`: Levels 1, Usage 0 (no
  `D3DUSAGE_AUTOGENMIPMAP`), Pool MANAGED. No D3DX function creates it, and nothing calls `GenerateMipSubLevels`
  or `D3DXFilterTexture`.
- **The terrain draw samples bilinear with MIPFILTER NONE** (verified): MINFILTER LINEAR, MAGFILTER LINEAR,
  MIPFILTER NONE, set by the BILERP filter table and forced again by `ApplyTexture` for textures without mips.
  MIPMAPLODBIAS and MAXMIPLEVEL are never set (verified), so they keep the D3D defaults of 0 (inference).
- **There is no texture quality option** (verified). The settings keys hold no texture quality, mip or filter
  entry. `TextureResolution` is a UI window XML attribute.
- **Faithfulness:** as in the EC, a land atlas with mip levels differs from KR, which minifies a single bilinear
  level.

## 1. Creation

The chain from the terrain layer to the D3D texture:

```
UOTerrain::LoadTerrainLayerTexture            0x0044b180
  texture request through [0x00c9dc70]+0x84, vtable +4; stage texture set by 0x004129a0
UOTextureFactory (vtable 0x00b575cc) slot 0   0x004b9110   (calls the ctor)
  UOTextureData::UOTextureData                0x004b8f60
    NiSourceTexture::Create                   0x00856f20   (called at 0x004b8ffe)
NiDX9SourceTextureData::Create                0x009441e0
  converter vtable +0x14 (ConvertPixelData)   0x008643b0   (called at 0x0094468d)
  NiDX9SourceTextureData::CreateSurf                0x009434d0
    IDirect3DDevice9::CreateTexture           MOV EAX,[ECX+0x5c]; CALL EAX at 0x009435b5
```

The RTTI names are `UOTextureData` 0x00b575bc, `UOTextureFactory` 0x00b575cc, `TextureManager` 0x00b60b1c
and `NiSourceTexture` 0x00b51b9c. `TextureManager`'s direct load (0x005433d0, the analogue of the EC's
`LoadTextureDirect`) also builds a `UOTextureData`.

The steps (all verified unless marked):

- **Format preferences.** `UOTextureData::UOTextureData` builds `{PixelLayout 6, AlphaFormat 3, MipMapped 0 =
  NO}` at 0x004b8fb6-0x004b8fc6. It calls `NiSourceTexture::Create(&path, &prefs, hint, 0)` at 0x004b8ffe, with
  the load-direct hint `byte [0x00c3b124]`.
  - `Create` copies the preferences to +0x18, +0x1c and +0x20 and the hint to +0x41.
  - It preloads when `[0x00bf7148]` is 1.
- **The D3DX path is dead.** `NiDX9SourceTextureData::LoadTextureFile` 0x00943f10 runs only when the hint
  (+0x41) is set. It accepts .bmp, .tga and .dds and calls the non-Ex `D3DXCreateTextureFromFileInMemory` at
  0x009440ec, which would build a full mip chain. The hint `byte [0x00c3b124]` is 0 in the image and has reads
  only, no write.
- **The mip flag.** `NiDX9SourceTextureData::Create` computes `m_bMipmap = mip == YES || (mip == DEFAULT &&
  ms_bMipmapByDefault)` at 0x0094459f-0x009445c5. `ms_bMipmapByDefault` is `byte [0x00c3b138]`: 0 in the image,
  two reads and no write. So `m_bMipmap` is false for the terrain path (NO), and for any MIP_DEFAULT caller.
- **The converter.** `NiDevImageConverter::ConvertPixelData` 0x008643b0 is vtable 0x00a986b8 +0x14. It is
  installed by the ctor 0x008652f0, and FUN_005403f0 registers it as the image converter (0x00540497 →
  0x0085f7d0, global 0x00c3b22c). It calls `GenerateMipmapLevels` 0x00861ed0 only if all of the following hold
  (the gate is at 0x008644d5-0x00864534):
  - the `bMipmap` argument is set;
  - the source has at most one level (`[EBP+0x60] <= 1`);
  - both sides are powers of two;
  - the destination format is 0, 1, 8 or 9: RGB, RGBA, BUMP or BUMPLUMA (inference from the 2.6 source's
    condition).

  With the flag false, no mips are generated.
- **The D3D texture.** `CreateSurf` pushes the following, all checked against the pushes at
  0x00943587-0x009435b1:
  - Width `[ESI+0xc]`, Height `[ESI+0x10]`;
  - Levels EDI = the pixel data's levels − skip;
  - Usage 0;
  - Format EBX, from 0x00942b60;
  - Pool 1 = MANAGED;
  - `&tex`, and NULL.

  The levels come from the pixel data, which has one: the DDS files carry one level (mipMapCount 0, measured
  before this study), and the converter generates none. For a non-power-of-two texture without device caps flag 8,
  the levels are forced to 1 (0x00943529).
- **The skip level.**
  - `ms_uiSkipLevels` is word `[0x00c3bd10]`. It is written only by 0x009251c0 (`SetMipmapSkipLevel`); the getter
    is 0x009251d0.
  - Both are referenced only from the renderer vtable data at 0x00aac284 and 0x00aac288, with no direct call.
  - `CreateSurf` clamps the skip to levels − 1 (0x0094354a-0x00943554), so a one-level texture is unaffected.
- **The other D3DX imports.**
  - `D3DXCreateTextureFromFileInMemoryEx` is called only at 0x0073cba9, in FUN_0073cab2 (MipLevels 1, Pool 3
    SCRATCH, Filter and MipFilter −1). That function has no references.
  - `D3DXCreateTexture` has no call site.
- **`MipmapLevels` and `m_uiMipmapLevels`.** `MipmapLevels` (used by FUN_008bb670) and `m_uiMipmapLevels`
  (0x0085c588) are Gamebryo object-viewer strings. The CSV header `Index,...,Width,Height,Mip Levels` (0x00b7e818)
  has no references.

## 2. Sampling

- **The terrain map's filter.** `LoadTerrainLayerTexture` sets the map flags to `(f & 0xf1ff) | 0x3100` at
  0x0044b329-0x0044b339: filter BILERP, clamp WRAP_S_WRAP_T.
- **Binding the stages.** `UODefaultTerrainLayer::SetupFourStages` 0x00549c30 binds each stage through
  `BindShaderMapToTextureStage` 0x00543df0, which:
  - sets the stage's texture;
  - calls `NiD3DTextureStage::SetFilterMode` 0x00919890 with `byte [map+5] & 0xf`;
  - calls `SetClampMode` 0x00919830 with `(word [map+4] >> 12) & 3`.
- **The table.** `SetFilterMode` reads the 12-byte entries of the table at 0x00c3bb78: MAG at +4, MIN at +0, MIP
  at +8. It sets each through 0x0091e730(type, value, 0, 0). `NiDX9Renderer::InitializeDeviceCaps` 0x00924c00
  (called once, from 0x0092d8b8) fills the table. The register values are set first: EBX = 1 at 0x00924ce1,
  EDI = 2 at 0x00924d36, EAX = 0 at 0x00924dd1. Then the writes at 0x00924dd1-0x00924e52 give:

  | mode | MIN | MAG | MIP |
  |---|---|---|---|
  | 0 NEAREST | 1 POINT | 1 POINT | 0 NONE |
  | **1 BILERP (terrain)** | **2 LINEAR** | **2 LINEAR** | **0 NONE** |
  | 2 TRILERP | 2 | 2 | 2 |
  | 3 NEAREST_MIPNEAREST | 1 | 1 | 1 |
  | 4 NEAREST_MIPLERP | 1 | 1 | 2 |
  | 5 BILERP_MIPNEAREST | 2 | 2 | 1 |

  There is no anisotropic entry. The address-mode table at 0x00c3bbc0 holds (3,3), (3,1), (1,3) and (1,1).
- **The no-mip override.**
  - `NiDX9TextureManager::PrepareTextureForRendering` 0x0094b790 returns `bMipmap = word [+0x60] > 1`
    (0x0094b8b6). That is false here.
  - `NiD3DTextureStage::ApplyTexture` 0x0091a8a0 sets TEXCOORDINDEX, prepares the texture (through
    `[0x00c3ba24]+0x6c0`, vtable +0xc) and calls SetTexture.
  - Then an inlined `ModifyFilterMode` sets `SetSamplerState(stage, [0x00bf9048] = 7 MIPFILTER, 0 NONE)` at
    0x0091a9b7 when the texture has no mips and the cached value is not 0.
  - SRGBTEXTURE (`[0x00bf9058]` = 11) is set to 0 at 0x0091aa0f.
  - The standalone `ModifyFilterMode(bMipmap, bAllowMiplerp)` at 0x0091a630 (not a defined function) matches the
    2.6 source.
- **Unset states.** The D3DSAMP map at 0x00bf9030 holds 1 to 13 (memory read). Its entries for MIPMAPLODBIAS
  (0x00bf904c), MAXMIPLEVEL (0x00bf9050) and MAXANISOTROPY (0x00bf9054) have no references. The renderer never
  sets those states, so they keep the D3D defaults of 0, 0 and 1 (inference). The generic sampler setter is
  0x0091a3f0 (cache at renderer `[0x00c3ba28]+0x19a0`, device at +0x2238).

## 3. Quality option

- **Settings keys** (0x00b55740-0x00b5585c): eNPCVendorFilter, eMobileFilter, fullScreen, showWindowFrame,
  showShadows, useFullScreen, displayLegacyWorldArt, displayLegacyContainerArt, displayFoliage, viewportEnabled,
  viewportSize, viewportPos, mobAnimCache, diskCache, minFreeSystemMemory, gamma, particleLOD, framerateMax.
- None of them names texture quality, mips or filtering (verified).
- **`TextureResolution`** (0x00b769e0) is compared in FUN_006cdf86 (0x006ce453). It sits among UI window
  attributes (UpOffset, filtering, mirrorTexCoords, textureScale, TexDims, BackgroundColor, backgroundtexture). It
  is a UI XML attribute, not a world-texture setting.
- **`displayLegacyWorldArt`** chooses the art source, not its filtering (by name; not traced here).

## 4. Other textures

World-art, legacy and terrain-texture loads all go through `UOTextureFactory` → `UOTextureData` with MipMapped
NO (verified for the factory and the ctor). Every texture stage passes through the same `ApplyTexture` override,
so a texture without mips is never sampled with a mip filter. No map in either client is created with TRILERP.
The sprite filter is BILERP, or NEAREST when tileart +0x38 bit 2 is set
(`../ghidra-kr-atmosphere/results/uokr_atmosphere.md`).

## Open questions

- No direct caller of `SetMipmapSkipLevel` 0x009251c0; it is reachable only through the renderer vtable. This is
  moot for one-level textures.
- The undefined code at 0x0093f6c1-0x0093f727 reads the filter table. It is probably the fragment-shader filter
  lookup for effects (inference); it is not on the terrain path.

## Reproduction

The probe scripts are in `..` (see `../README.md`). The probe outputs used for this file are `uokr_sites.txt`,
`uokr_refs1.txt` to `uokr_refs9.txt` and `uokr_ptr1.txt` to `uokr_ptr3.txt`, in
`/home/claudio/rust-target/uodynamapper-scratch/texture-mips/`.
