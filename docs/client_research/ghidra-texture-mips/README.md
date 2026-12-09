# ghidra-texture-mips

This study asks whether the Enhanced Client (`UOSA.exe`) and Kingdom Reborn (`UOKR.exe`) give their terrain
(land) textures mip levels, and whether their terrain draws sample them. The answer decides whether mip levels in
Dynamapper's land atlas are faithful to the clients.

**Short answer: no, in both clients.** The textures are created with one level (MipMapped NO, Usage 0, Pool
MANAGED; the D3DX path that would build a chain is never taken). The terrain stages use BILERP, which is MIN and
MAG LINEAR with MIPFILTER NONE, and the renderer forces MIPFILTER NONE again for any texture without mips. No
quality option changes this.

Findings:

- [results/uosa_texture_mips.md](results/uosa_texture_mips.md): the Enhanced Client;
- [results/uokr_texture_mips.md](results/uokr_texture_mips.md): Kingdom Reborn.

Each result is marked **verified** (read in the disassembly) or **inference**, and its addresses are given with
the client version. Research only: no rendering code was changed.

## Programs

Both are in the Ghidra project `UOSA`. They were imported read only, never executed, and auto-analysed by earlier
studies.

| Ghidra program | Source | SHA-256 |
|---|---|---|
| `/UOSA.exe` | `_Ultima Online Enhanced/UOSA.exe` 4.0.102.3 | `5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50` |
| `/UOKR.exe` | `UO - Old KR/UOKR.exe` 2.58.0.6 (version resource; `buildinfo.txt`'s 2.53.0.2 is stale) | `1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43` |

The client folders are under `/mnt/dati/_proj_local/_uo_clients/`.

This study renamed the following `UOKR.exe` functions in the Ghidra database, and saved it:

- `UOTextureData::UOTextureData` 0x004b8f60;
- `NiSourceTexture::Create` 0x00856f20;
- `NiDX9SourceTextureData::Create` 0x009441e0;
- `NiDX9SourceTextureData::LoadTextureFile` 0x00943f10;
- `NiDX9SourceTextureData::CreateSurf` 0x009434d0;
- `NiDX9TextureManager::PrepareTextureForRendering` 0x0094b790;
- `NiD3DTextureStage::ApplyTexture` 0x0091a8a0;
- `NiD3DTextureStage::SetFilterMode` 0x00919890;
- `NiD3DTextureStage::SetClampMode` 0x00919830;
- `NiDX9Renderer::InitializeDeviceCaps` 0x00924c00;
- `NiDevImageConverter::ConvertPixelData` 0x008643b0;
- `BindShaderMapToTextureStage` 0x00543df0.

`UOSA.exe` already had the names it needed. The EC's `SetMipmapSkipLevel` 0x00757ee0 and the KR's
`ModifyFilterMode` 0x0091a630 lie outside any defined function and were left unnamed.

## Scripts

All three are read-only GhidraScripts: they write a text report and never change the program. Each output file is
opened with `CREATE_NEW`, so the run fails rather than overwrite an old report. Arguments are split on whitespace;
write a space in a path as `%20`.

Run them through the ghidra-mcp bridge:

```
run_ghidra_script(program="UOKR.exe",
                  script_name="<repo>/docs/client_research/ghidra-texture-mips/<Script>.java",
                  args="<scratch>/<report>.txt <tokens>")
```

Here `<scratch>` is `/home/claudio/rust-target/uodynamapper-scratch/texture-mips`.

Every report starts with the program's PE FileVersion and SHA-256.

### TexMipsProbeSites20261209.java

`TexMipsProbeSites20261209.java OUTPUT_FILE` writes three lists:

- every imported `D3DX*` function and each call site, direct, through the IAT slot or through a thunk, with the
  14 instructions before the call (the pushed arguments);
- every `CALL [reg+0x114]` (`SetSamplerState`) and `CALL [reg+0x5c]` (`CreateTexture`). The engine also calls
  through `MOV reg,[reg+off]; CALL reg`, which this pass misses; use the `callslot:` token of the FindPtr probe
  for those;
- the strings matching a mip, filter or texture-quality pattern, with the functions that reference them.

### TexMipsProbeRefs20261209.java

`TexMipsProbeRefs20261209.java OUTPUT_FILE token...` takes these tokens:

- `ref:ADDR`: every reference to ADDR, with the reference type, the instruction and the function;
- `call:ADDR`: every call to ADDR, with the 8 instructions before it;
- `vt:ADDR:N`: the N 4-byte slots of the vtable at ADDR and their targets.

For example, `uokr_refs6.txt` was made with `call:0x00924c00 ref:0x009251c0 ref:0x009251d0`.

### TexMipsProbeFindPtr20261209.java

`TexMipsProbeFindPtr20261209.java OUTPUT_FILE token...` takes these tokens:

- `0xVALUE`: every 4-byte little-endian occurrence of VALUE in initialized memory, with the nearest symbol and
  the offset from it. Use it to read a vtable slot off a function address;
- `callslot:0xOFF`: every `CALL [reg+OFF]`, and every `CALL reg` whose register was loaded from `[reg+OFF]` within
  the 4 instructions before, with 10 instructions of context.

For example, `uosa_ptr1.txt` was made with `0x00757ee0 0x00757ef0`, and `uosa_ptr2.txt` with
`callslot:0xa4 callslot:0xa8`.

## Gamebryo source

The Gamebryo 2.6 source was used for the names and the control flow (`NiTexture.cpp`, `NiSourceTexture.cpp`,
`NiDevImageConverter.cpp`, `NiDX9SourceTextureData.cpp`, `NiD3DTextureStage.cpp` and `NiDX9TextureManager.cpp`). It was
extracted to the scratch folder (`gb26/`) and is not part of the repository.
