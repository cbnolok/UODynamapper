# Atlas page compression

How the packages' atlas pages are stored and encoded, what each choice costs, and which others were measured and
turned down. Today:

| Pages | Stored as |
|---|---|
| Art, Enhanced land, auxiliary textures | BC7, no RDO, encoded on the GPU at UltraFast, Zstd 19 |
| Mobile animations | BC7, no RDO, encoded on the GPU at Fast, split into fields, Zstd 17 ([`bc7_anim_supercompression.md`](bc7_anim_supercompression.md)); the Classic ones with a [grey mask](#the-mask-in-mobile_anim_cc) |
| Enhanced single gumps | BC7, or BC1 for those in the Classic colour space, Zstd 19 |
| Classic single gumps, Classic land, gump paperdoll atlas pages, paperdoll frames, atmosphere maps, light textures | lossless RGBA8888, Zstd 19 |

BC7 is every packer's default where the package takes it (the user, 2026-11-22: "at this point in the converter I'd
always default to block compressed textures"). The writer stores a page as one LZ4 HC block when that is at most 20 %
larger than one Zstd frame, and otherwise in independently decoded Zstd strips when they pay. The rules are in
`lib/udd-conv/src/atlas/page_compression.rs`. A Classic page barely gets smaller as BC7; what BC7 buys there is VRAM.

Unless a section says otherwise, times are from a Ryzen AI 9 365 (10 cores, 20 threads) with a Radeon 880M (RADV),
sizes are the blocks of each page compressed alone, and PSNR is RGB over the texels with alpha > 0.

## Codecs compared

A lossless Enhanced art page is 4096×2048 RGBA8888, 32 MiB raw. As one Zstd 19 frame it took 72–90 ms to read, against
2 ms to copy the same bytes. Painted art changes colour at almost every pixel, so it decodes at 430–450 MB/s for
4.5–5.3:1, where Classic art gets 12:1 at 1.5 GB/s. One page on one thread, best of 3 (2026-11-19; runs vary by about
15 % between sessions):

| Codec, Enhanced art page 0 (32.0 MiB raw) | Size (MiB) | Decode (ms) | Encode (ms) |
|---|---:|---:|---:|
| zstd 7 | 9.27 | 50 | 633 |
| **zstd 19 (shipped)** | **7.16** | **75** | **17 374** |
| lz4 hc 12 | 11.91 | 24.2 | 3785 |
| zlib-ng 9 | 9.54 | 99 | 1933 |
| libdeflate 12 | 8.92 | 71 | 10 374 |
| brotli q11, window 24 | 6.26 | 187 | 88 024 |
| bzip2 9 | 8.17 | 1429 | 2885 |
| xz 9 | 5.80 | 420 | 23 379 |

- LZ4 HC is the only codec that decodes faster, for files 1.7–2× larger. Classic page 0 ranks the codecs the same way
  (zstd 19 1.31 MiB in 10 ms, lz4 hc 12 2.63 MiB in 5.2 ms).
- A PNG-style filter before Zstd made the pages 10 to 100 % larger: it breaks the long matches over transparent areas and
  repeated sprites.
- Not measured: Oodle Kraken and Leviathan (proprietary), lossless WebP and JPEG XL (50–200 MB/s), GPU decompression
  (GDeflate and nvCOMP are not available through wgpu).

## Strips

A page is slow because one thread decodes one frame. Stored as independent Zstd frames of 128 rows
(`PAGE_STRIP_ROWS`), it decodes on several threads. The price is size, since a strip cannot match bytes outside itself:

| Zstd 19, 20 threads, best of 5 | One frame | 128-row strips (16) | 256-row (8) | 512-row (4) |
|---|---:|---:|---:|---:|
| Enhanced art page 0 | 7.16 MiB, 75–90 ms | +9.2 %, 9.4 ms | +6.8 %, 13.4 ms | +4.0 %, 23.3 ms |
| Enhanced art page 4 | 6.02 MiB, 78–96 ms | +12.0 %, 10.4 ms | +9.0 %, 14.1 ms | +5.2 %, 25.5 ms |
| Classic art page 0 | 1.31 MiB, 10 ms | +35.5 %, 2.1 ms | +25.0 %, 2.5 ms | +16.2 %, 4.4 ms |

- **The rule** (`PAGE_STRIPS_WORTH`): a page of at least 12 MiB raw whose one frame is at least 3 MiB and whose strips add
  at most 10 %. On the lossless packages that took 5 of the 9 Enhanced art pages and 1 of the 6 land pages, for 4.3 % and
  2.2 % more package. All art pages then read in 367 ms instead of 759, all land pages in 130 instead of 159. The densest
  Classic land page takes strips too (4.07 MiB, +9.8 %). No 1× block page does: it decodes in 14 ms at most.
- **Strips spread the CPU, they don't lower it.** A page costs the same 72–77 ms of decode on any number of threads, so
  strips do nothing for a loader whose threads are all busy, such as a crowd of animations.
- **The level matters more in strips.** In 128-row strips, levels 7 to 15 are one setting (+29–33 % on Enhanced art, 50 ms
  of CPU against 77). Level 16 is the knee (+14.7 and +18.2 %, 65 ms). Level 17 matches 19 within 2 % at 6–8 % less CPU.
  Level 22 adds nothing. Brotli and xz are the only codecs smaller than one Zstd frame there, at 3× and 6× the CPU.
- **The format.** Bit 16 of the payload's Meta32 marks the strips. The frames are stored one after another as plain Zstd, so
  a reader that does not split them decodes them in order. A strip's height is a multiple of 8 rows, so it holds whole
  block rows. The reader decodes them on a pool of its own of at most 8 threads, where 16 strips take 10–11 ms.

## Block-compressed pages

Block data decodes 4–5× faster than RGBA for the same art, because it is a quarter or an eighth of the bytes and Zstd
finds little to match in it (CPU encoder, 8 threads for the strips):

| Page | Form | Raw | Zstd 19, one frame | Decode | Strips | LZ4 HC 12 | Decode |
|---|---|---:|---:|---:|---:|---:|---:|
| Enhanced art 0 | RGBA | 32.0 MiB | 7.16 MiB | 73 ms | +9.2 % | 11.97 MiB | 24 ms |
| | BC7 | 8.0 MiB | 5.36 MiB | 14 ms | +5.0 % | 6.18 MiB | 3.8 ms |
| | BC1 | 4.0 MiB | 2.58 MiB | 7 ms | +4.2 % | 2.90 MiB | 2.0 ms |
| Classic art 0 | RGBA | 15.6 MiB | 1.31 MiB | 10 ms | +35.5 % | 2.65 MiB | 5.1 ms |
| | BC7 | 3.9 MiB | 1.14 MiB | 4.0 ms | +23.9 % | 1.58 MiB | 1.2 ms |
| | BC1 | 2.0 MiB | 0.67 MiB | 2.5 ms | +23.9 % | 0.92 MiB | 0.7 ms |

### LZ4 HC within 20 %

LZ4 HC is Meta32 codec 3 (`Codec::Lz4Hc`, level 12): one LZ4 block with no size prefix, the raw size in the locator. The
20 % limit (`PAGE_LZ4_HC_MAX_GROWTH_PERCENT`) is the user's, 2026-11-19: "let's use 20% as threshold". LZ4 HC is
deterministic at a fixed level, so a patch stores the payload again byte for byte.

| Package at 1× | Pages | LZ4 HC larger by | Decode, Zstd 19 → LZ4 HC | Kept as LZ4 HC |
|---|---:|---:|---:|---:|
| `tex_art_ec`, BC7 | 10 | +16.6–32.4 % | 9.5–13.0 → 2.9–3.7 ms | 1 |
| `tex_land_ec`, BC7 | 6 | +25.5–49.7 % | 2.3–6.4 → 0.8–1.8 ms | 0 |
| `tex_art_ec`, RGBA | 9 | +52.3–73.1 % | 28–83 → 10–34 ms | 0 |
| `tex_art_cc`, RGBA | 46 | +43.8–130.5 % | 5.1–12.3 → 3.0–6.0 ms | 0 |

The rule pays on upscaled block pages: 512 rows of Enhanced art at 4×, BC7 with RDO 1, are 18.7 against 15.6 MiB and decode
in 11 ms on one thread, as fast as Zstd 19 in strips on 8 threads. The mobile animation pages do not use it (see
[`bc7_anim_supercompression.md`](bc7_anim_supercompression.md)).

### Upscaled pages, 1× to 4×

The size of an upscaled page as a multiple of the 1× RGBA page in one Zstd 19 frame. Lanczos3 for both Enhanced atlases
and Classic land; MMPX for Classic art at 2× and 4×, xBRZ at 3×. Measured on the first 512 rows of page 0:

| Atlas | Form | 2× | 3× | 4× |
|---|---|---:|---:|---:|
| Enhanced art | RGBA | 9.5 | 18.9 | 33.2 |
| | BC7 | 3.00 | 6.36 | 10.6 |
| | BC7 RDO 1 | 2.60 | 5.29 | 8.35 |
| | BC1 | 1.20 | 2.46 | 4.00 |
| Enhanced land | RGBA | 7.8 | 15.8 | 27.4 |
| | BC7 | 2.68 | 5.58 | 9.35 |
| | BC7 RDO 1 | 2.28 | 4.59 | 7.27 |
| Classic art | RGBA | 1.34 | 8.02 | 1.91 |
| | BC7 | 1.62 | 6.21 | 1.36 |
| | BC7 RDO 1 | 1.73 | 6.08 | 1.40 |
| Classic land | RGBA | 11.5 | 24.2 | 44.7 |
| | BC7 | 3.93 | 9.53 | 14.2 |
| | BC7 RDO 1 | 3.44 | 7.34 | 10.0 |

- **Interpolated upscales cannot stay lossless.** A whole lossless `tex_art_ec` would grow from 60 MB to about 570 MB at 2×.
- **RDO 1 is the smallest BC7 on interpolated pages**, 12–29 % below plain BC7 from 2× on.
- **MMPX keeps Classic art cheap and lossless**, and RDO makes MMPX pages larger: the upscale repeats identical blocks,
  which plain BC7 encodes alike and RDO's choices break apart. xBRZ invents colours, hence its 8×.

### BC1 with RDO

Not used. `uot_texture_codecs::bc1::rdo` is bc7enc_rdo's transform (`ert.cpp`) for 8-byte blocks. On interpolated pages
RDO 1 saves 4–8 % for 0.8–1.3 dB and RDO 2 9–13 % for 2–3 dB, where BC7's RDO 1 saves 12–29 %. It makes MMPX pages up to
19 % larger, and takes about 2 minutes a page on every thread.

### Trained dictionaries

Not used. A Zstd dictionary trained on other pages' strips made the 128-row strips +0.9 % (112 KiB) or −2.6 % (1 MiB) on
Enhanced art and +6.1 % or +1.4 % on Classic art, with 5–15 % slower decodes. A dictionary helps payloads of a few
kilobytes; a 2 MiB strip builds its own history in the first few.

## BC7 RDO on mobile animation pages

RDO changes blocks so that Zstd finds more matches. It is off by default in every packer (`NO_BC7_RDO_LAMBDA`), because it
saves bytes only at a λ that costs quality. 20 Classic pages (56.8 Mpx) and 16 Enhanced pages (48.0 Mpx), Zstd 9:

| Look-back (blocks) | λ | Classic size | Classic PSNR | Enhanced size | Enhanced PSNR | CPU, Classic |
|---|---|---|---|---|---|---|
| plain BC7 | | 13.69 MiB | 33.59 dB | 12.02 MiB | 31.95 dB | 4.6 s (encode) |
| 8 | 1 | −2.6 % | 32.33 | −2.0 % | 31.28 | 27 s |
| | 2 | −6.3 % | 30.55 | −4.8 % | 30.12 | 26 s |
| 64 | 0.05 | +0.2 % | 33.59 | −0.3 % | 31.96 | 132 s |
| | 0.5 | −1.8 % | 32.85 | −2.4 % | 31.56 | 119 s |
| | 1 | −4.8 % | 31.76 | −4.7 % | 30.89 | 122 s |
| | 2 | −10.4 % | 29.65 | −9.1 % | 29.42 | 109 s |

- **`--bc7-rdo` alone does nothing useful.** Without `--bc7-rdo-lambda` it takes `DEFAULT_BC7_RDO_LAMBDA`, 0.05: the package
  is no smaller, for 30 times the encode's CPU. λ 1 with look-back 64 is the setting worth offering, after a visual check.
- **A longer look-back pays per dB:** 64 saves 4.7–4.8 % at λ 1 where 16 saves 2.8–3.1 %, for 0.25–0.4 dB more.
- **Why it is slow:** each block tries every earlier block of its mode in the look-back, every run length 16 to 3 and every
  offset: about 2650 checks a block on a Classic page, 94 % of them decode trials. Of those, 84 % are mode 6 and 16 % mode 4.
  The error bound stops 99.97 % of them early.

The lossy levels in [`bc7_anim_supercompression.md`](bc7_anim_supercompression.md) are the better trade on these pages.

### Making it faster

The packers run one RDO per page in parallel, and `bc7/rdo_simd.rs` decodes the mode 6 and mode 4 trials, 99 % of the
decodes, four texels at a time. CPU of the 20 Classic pages, the same blocks in every row:

| Decode trials | λ 0.05, look-back 8 | λ 1, look-back 8 | λ 0.05, look-back 64 | λ 1, look-back 64 |
|---|---|---|---|---|
| scalar | 29.9 s | 29.8 s | 154.8 s | 135.2 s |
| AVX2 | 19.4 s | 18.5 s | 104.3 s | 90.3 s |
| AVX-512 | 20.2 s | 18.8 s | 110.6 s | 91.7 s |

- **AVX-512 is no faster:** this Zen 5 laptop runs it on 256-bit units, and a trial ends after three texels on average. It
  stays behind `limit_bc7_rdo_simd(Bc7RdoSimd::Avx512)`.
- **The CPU's blocks depend on the thread count.** The row chunks restart the look-back and the match state, and their size
  comes from the pool. Another machine writes other blocks, of the same size and quality to within noise.
- The rewrites of the scalar search that were tried and lost are in
  [`bc7_rdo_optimization_notes.md`](bc7_rdo_optimization_notes.md).

### BC7 RDO on the GPU

`uot_gpu_compute::bc7_rdo::Bc7RdoGpu` is a deterministic search of its own, not a port. It uses the CPU's price model and
error scales, but updates the match state after each block, as `ert.cpp` does, where the CPU updates it during a block's
search. Ties go to the nearest block, then the longest run, then the lowest offset, and the chunks are the page's. So its
blocks depend only on the page, λ and the look-back. It refuses relative movement and the two-match search.

| Pages, λ 1 | Look-back | CPU wall | GPU wall | CPU size, PSNR | GPU size, PSNR |
|---|---|---|---|---|---|
| Classic | 8 | 1.19 s | 0.66 s | −2.6 %, 32.33 | −3.2 %, 32.20 |
| | 64 | 5.42 s | 1.65 s | −4.8 %, 31.76 | −6.3 %, 31.50 |
| Enhanced | 8 | 0.99 s | 0.52 s | −2.0 %, 31.28 | −2.6 %, 31.21 |
| | 64 | 4.53 s | 1.39 s | −4.7 %, 30.89 | −6.2 %, 30.74 |

At equal quality it is as small as the CPU's or a little smaller (0.3 to 1.5 %). A full Classic mobile pack at λ 1,
look-back 64 and Zstd 9 takes 164–170 s against 397.5 s, for 810 486 376 bytes against 823 320 535. `--bc7-rdo-device
auto|cpu|gpu` picks the device. A prototype without the continuation and REP0 prices landed in the same place (−6.1 %,
31.59 dB): those prices move the choices, not the curve.

## BC7 encode on the GPU

`uot_gpu_compute::page_encode::PageEncoderGpu` encodes whole pages with block_compression's port of the ISPC kernels.
`--bc-encode-device auto|cpu|gpu` picks the device; Auto takes the GPU for BC7 pages and BC1 gumps when there is an adapter,
and falls back to the CPU with a warning. The Enhanced gumps, the effects and the radar stay on the CPU.

Quality against the CPU encoder (`AnalyticalWide`), Zstd 9, before the optimizations below (which leave the qualities and
make every size a little smaller):

| Pages | CPU | GPU UltraFast | VeryFast | Fast | Basic |
|---|---|---|---|---|---|
| Classic mobile, 20 | 13.69 MiB, 33.59 dB | +0.5 %, 33.32 | +4.1 %, 34.94 | +9.6 %, 35.92 | +9.8 %, 36.18 |
| Enhanced mobile, 16 | 12.02 MiB, 31.95 dB | +0.5 %, 31.65 | +4.8 %, 33.31 | +9.8 %, 33.88 | +10.1 %, 34.17 |
| Classic art, 20 | 4.15 MiB, 33.36 dB | +0.5 %, 33.15 | +5.7 %, 35.33 | +10.0 %, 36.26 | +10.3 %, 36.54 |
| Enhanced art, 16 | 9.05 MiB, 37.86 dB | +0.0 %, 37.85 | +1.8 %, 39.23 | +7.7 %, 40.45 | +8.6 %, 40.57 |
| Enhanced land, 6 | 12.31 MiB, 41.30 dB | +1.1 %, 41.64 | +1.6 %, 42.28 | +13.9 %, 44.25 | +14.9 %, 44.40 |

- **UltraFast is the CPU's quality**, so the packers use it (`GPU_BC7_QUALITY`). VeryFast and above gain 0.6–3 dB for
  2–15 % in size and 5–20 times the time.
- **The mobile animations take Fast** (`MOBILE_ANIM_BC7_QUALITY`, since 2026-11-28), which removes most of the washed blocks
  that SPAN 2x shows: [`mobile_animation_motion.md`](mobile_animation_motion.md), "Pale patches on the hooves at SPAN 2x".

### Optimizing the GPU BC7 encode

Auto moved BC7 to the GPU only after this work (the user, 2026-11-22: "let's wait for the wgpu version and check if that
could be further optimized"). Before it, the GPU was no faster than 20 CPU threads and its packs 1–2.5 % larger. Now the
encode is 2.3 to 2.9 times as fast and the Classic art, Enhanced art and land packs together are 0.5 % smaller than the
CPU's (93 750 949 bytes against 94 227 630). A pack takes about as long either way: reading the sources and Zstd weigh more.

1. **One-colour blocks are the CPU's solid block**, made on the CPU and never sent. 43 to 67 % of a sprite or art page's
   blocks are transparent.
2. **The other blocks go up packed**, 1024 to a row, and are put back in their places.
3. **An all-opaque block of a page with alpha skips modes 4 and 5 and keeps its p-bits at 1** in modes 6 and 7. A p-bit of
   0 decodes alpha 254 (252 in mode 7) and makes the p-bits and alpha endpoints noise to Zstd. On land, mode 6 alone gives
   up 0.6 dB of the GPU's 2.2 dB lead over the CPU and takes 4 % off its bytes.

| Pages of a whole pack, Zstd 19 | CPU wall | GPU wall | Size vs CPU | PSNR CPU / GPU |
|---|---|---|---|---|
| Classic art, 232 | 1.16 s | 0.49 s | +0.2 % | 33.04 / 32.69 dB |
| Enhanced art, 89 | 0.75 s | 0.33 s | −0.9 % | 42.19 / 42.24 dB |
| Enhanced land, 8 | 0.26 s | 0.09 s | −2.0 % | 50.01 / 51.55 dB |

Not taken: reading the texels straight from the page instead of a block list (slower or level); overlapping the transfers
with the kernel (they are a tenth of the wall).

### Bounds checks off

Both kernels compile without bounds checks (`KERNEL_CHECKS` in `block_encode.rs`), which makes the BC7 kernel 1.6 times as
fast for the same blocks: 0.130 → 0.079 s on the 20 Classic mobile pages. The gain comes from naga's clamps (`Restrict`) on
local arrays in the inner loops. **Loop bounding and the integer division checks stay on:** without loop bounding RADV on
Navi encodes BC7 wrongly (found by block_compression 0.9.1). The cold compile time is level.

An index out of range is now undefined behaviour, so an edit of `bc7.wgsl` or `bc1.wgsl` must keep these guards. RADV has
robustBufferAccess2 and robustImageAccess, which also bound the texture and the output buffer; on a driver without them
these guards are all there is.

| Index | What keeps it in range |
|---|---|
| Block, `array<f32, 64>` at `16 * channel + texel` | loops to 4 or `settings_channels()`, which is `min(settings.channels, 4)`; texel < 16 |
| Endpoints, 24 at `8 * subset + 4 * end + channel` | subset < 3 from the mode's literal `pairs`; the pattern table holds no subset 3 |
| Quantized weights, `vec2<u32>` at `k0 >> 3` | the skip table's nibbles are at most 15 |
| Weight tables, 16 | the index is clamped to `1..levels - 1` first |
| Partition tables, 128 | `best_part_id` starts at −1, so they are read through `partition_entry`, masked to 127 |
| Partition lists, 64 | `part_count` and `partial_count` are clamped to `PARTITIONS` |
| Packed block, 5 words | every mode writes exactly 128 bits |
| `MODE5_SOLID_ENDPOINTS`, 256 | `channel_byte` clamps to 0..255 |
| Source texture | `texel_coordinates` clamps to the last row and column |
| Output buffer | `store_data` returns past `arrayLength`; `add_frame_at` asserts the size on the CPU |

## GPU block encoding (uot-gpu-compute)

`MobileBlockEncoder` runs our copies of block_compression 0.11.0's kernels (MIT, CREDITS.md). The renderer uses it for the
SPAN and RIFE frames, the converter for pages and gumps.

- **BC7 blocks are the crate's byte for byte** (0 of 188,169 differ), but for the two kinds above, which are the CPU
  encoder's. `our_kernels_encode_as_block_compression` checks both.
- **The numeric settings stay in a storage buffer.** As WGSL constants, up to 0.3 % of the blocks came out different. Only
  the modes a profile tries are constants, one pipeline per profile
  ([`shader_compile_progress.md`](shader_compile_progress.md)).
- **BC1 has punch-through alpha here**, which the crate's has not: a block with a texel of alpha below 128 is encoded in
  three-colour mode, index 3 transparent black, as the CPU's is. In a four-colour block whose endpoints come out equal (415
  of 62,629) we write index 0: a decoder reads such a block in three-colour mode, where index 3 would be transparent.
- **BC1 is 0.57 to 0.75 dB below the CPU's** in the four-colour blocks (ISPC's endpoint search), its alpha exact. The 3397
  single Classic gumps encode in 0.37 s against 3.95 to 5.22 s, 0.2 % smaller, at 32.07 against 32.59 dB. `pack-gumps` takes
  12.4 to 12.7 s instead of 16.7. More `refine_iterations` might close the gap, but the opaque blocks would no longer match
  the crate's.
- **Cold compile** (RADV): BC7 UltraFast 5.4 to 8 s, Slow 22 s, BC1 0.25 s; warm 5 to 15 ms each.

## Formats for the Classic pages

Classic animation frames and art hold alpha 0 and 255 only and 1555 colours; the frames have a palette of up to 255
colours per animation. Of the mobile pages' blocks 61 % are transparent, 21 % all opaque, 17 % mixed. 20 pages each
(2026-11-22), PSNR over the texels of alpha 255:

| Format | VRAM bpp | Mobile, Zstd 19 | PSNR | Art, Zstd 19 | PSNR |
|---|---:|---:|---:|---:|---:|
| RGBA8888 | 32 | 14.50 MiB | lossless | 4.58 MiB | lossless |
| 1555 | 16 | 13.51 | lossless | 4.25 | lossless |
| R8 palette indices, without the palettes | 8 | 12.20 | lossless | | |
| BC7 CPU | 8 | 13.18 | 33.59 dB | 4.04 | 33.36 dB |
| BC7 GPU UltraFast | 8 | 13.15 | 33.31 | 4.04 | 33.13 |
| BC7 GPU VeryFast | 8 | 13.66 | 34.93 | 4.26 | 35.31 |
| BC7 GPU Fast | 8 | 14.62 | 35.91 | 4.47 | 36.25 |
| BC1 CPU | 4 | 7.71 | 30.09 | 2.42 | 31.12 |
| BC1 GPU | 4 | 7.72 | 29.58 | 2.42 | 30.66 |
| BC2 | 8 | 8.51 | 29.99 | 2.65 | 30.55 |
| BC3 | 8 | 8.56 | 29.99 | 2.66 | 30.55 |

- **Binary alpha costs BC7 nothing at the cutoff:** at most 2 of 77 Mpx change side.
- **BC2 and BC3 are never worth it on these pages:** no better colour than BC1, 10 % more bytes, twice the VRAM. BC4 and
  BC5 carry no RGB.
- **The opaque profile on the all-opaque blocks** does not pay: nothing at UltraFast, and at Basic it is worse per byte than
  VeryFast on the whole page.
- **The colour under transparent texels** reaches no pixel: the renderer's client filter blends premultiplied, and the other
  taps are nearest ([`art_alpha_passes.md`](art_alpha_passes.md)). A straight linear tap would bring back a dark fringe.

### Palette indices for the Classic animation frames

Not built: the lossless alternative to BC7 at the same VRAM. Every one of the 140 050 animations (body, action and
direction) fits 255 colours and a transparent index. The 115 232 distinct palettes take 27.95 MB as 1555, 15.80 MB at Zstd
19. Directions do not share a palette: merged per body and action, 3 901 of 22 109 pass 255 colours. Scaled from 20 pages,
the package would be about 738 MiB of indices and 15 MiB of palettes, against about 797 MiB of BC7: 5 % smaller.

It is a UDDP format change, so it needs the user's confirmation. The renderer would need an `R8Uint` page array, a storage
buffer of palettes, a palette offset per instance and per crossfade frame, and four loads for a bilinear tap. The SPAN and
RIFE frames would stay BC7.

### BC7 frames as they show, at 1x and after SPAN

BC7 UltraFast is not visibly worse than lossless on the Classic frames, at 1x, magnified 4x or after SPAN 2x (judged by eye
on a human, an orc and a rider in Britain, 2026-11-22). 200 frames:

| 1x input | 1x vs lossless | SPAN 2x vs SPAN of lossless | The game's 2x (SPAN, then BC7 UltraFast) |
|---|---|---|---|
| lossless | lossless | lossless | 35.86 dB |
| BC7 UltraFast | 33.14 dB | 32.35 dB | 31.36 dB |
| BC7 VeryFast | 34.69 dB | 33.87 dB | 32.28 dB |
| BC1 | 29.45 dB | 29.10 dB | 28.61 dB |

SPAN does not amplify the blocks' error: 1.2 times the 1x error in MSE, and no texel's alpha changes side at UltraFast.

### A "don't care" colour for the transparent texels

**Not adopted** (2026-11-23). A BC7 kernel that ignores the colour of the texels of alpha 0 gains quality but costs size,
because Zstd finds the stored black in the endpoints of nearly every edge block. The threshold was 1 %.

| Pages, against UltraFast | Zstd 19 | Opaque PSNR | Edge blocks' PSNR |
|---|---|---|---|
| Classic mobile | +3.4 % | 33.31 → 33.98 | 31.50 → 33.25 |
| Classic art | +4.7 % | 33.13 → 34.19 | 30.83 → 33.45 |
| Enhanced mobile | +4.2 % | 32.11 → 32.57 | 29.13 → 31.21 |

- Filling the transparent texels before the encode instead costs more for less: with the nearest colour +8.8 % on the
  Classic mobile pages, with the block's mean +5.1 %.
- The kernel took a fifth more time, and 9 to 34 of 89,087 opaque blocks drifted from the crate's, since the compiler
  handles the changed functions' floating point differently.
- **Left open:** the renderer's own encodes alone, which cost no disk. They would gain 2.1 dB on SPAN's frames and 0.8 dB on
  RIFE's. That needs a pipeline of its own, so that the packers keep today's blocks.
- **How it worked:** a texel of alpha 0 counts in alpha alone. Its colour leaves the error and the index choice
  (`block_quant`) and the least-squares fit (`opt_endpoints`), and is the mean of the block's other texels for the first
  fit. Give the alpha path functions of its own, so that the opaque blocks stay the crate's. The patch is in git history:
  `git show 319d200a:docs/agent_notes/atlas_page_compression/dont_care.patch`.

### RIFE in-betweens from the BC7 frames, looked at

The in-betweens RIFE makes from BC7 frames differ from those made from lossless ones, but not visibly, in motion at zoom 1
or in game at 2.5x (2026-11-23). They are other in-betweens, not worse ones. 1594 of them, over 341 bodies:

| Input | In-between vs from lossless | Texels that change side | Median, p10, worst |
|---|---|---|---|
| BC7 UltraFast | 25.31 dB | 19,872 | 28.8, 19.5, 4.6 dB |
| "don't care" kernel | 26.48 | 17,096 | 30.8, 22.3, 9.3 |
| lossless with noise of ±2 | 29.55 | 5,695 | 31.7, 25.2, 8.7 |
| lossless with noise of ±10, the RMS of UltraFast | 25.14 | 21,725 | 28.5, 20.7, 6.3 |

- **The flow moves, not the colours.** With only the flow taken from the BC7 frames the error is 26.16 dB, with only the
  colours 33.31 dB. A flow that differs by a fraction of a pixel lands a speckle or an edge one texel away, because the merge
  warps nearest. Noise without block structure does as much harm.
- **The worst cases** are frames of a few texels, dithered sprites, and pairs that move far (a death fall jumping 30 px),
  where the lossless in-between is itself a smear.
- **There is no cheap fix:** snapping the alpha changes 13 of the 19,872 texels, and rounding to 1555 loses 0.26 dB. Exact
  in-betweens need lossless frames, or in-betweens made at pack time.
- A measurement of its own must anchor a Classic frame at (`center_x`, `height + center_y`), as the game does. By `center_y`
  alone, frames of different heights are misplaced.

### BC1 for the Classic creatures

**Not adopted, for every body or for the large ones** (2026-11-23). It would save disk, but almost no VRAM, and it shows on
textured bodies at 3x.

| Bodies by median frame side | Bodies | Frames | BC7 on disk | Saved with BC1 |
|---|---:|---:|---:|---:|
| all | 739 | 100 % | 816.7 MiB | about 340 MiB |
| from 64 px | 209 | 14.4 % | 626.9 MiB | about 270 MiB |
| from 128 px | 62 | 4.4 % | 430.8 MiB | about 195 MiB |
| from 192 px | 19 | 1.5 % | 258.6 MiB | about 115 MiB |
| from 256 px | 5 | 0.6 % | 157.6 MiB | about 70 MiB |

- **VRAM:** the drawn frames are copied into an atlas of fixed size, 8 pages of 1024² and 16 for the upscaled frames. BC1
  would save at most 12 MiB, or hold twice as many frames.
- **Quality on the 16 large bodies:** 30.28 against 34.37 dB at 1x, 29.49 against 31.97 dB on the game's 2x frames, 24.47
  against 27.44 dB on the in-betweens (RIFE amplifies it). At 1x nobody can tell; at 3x the crab-shelled 1404 and the
  dragon's wings turn blotchy.
- **It needs** a pixel format per page (a UDDP format change), a third atlas array in the shaders, and BC1 for the frames
  generated from those clips. If disk ever becomes the constraint, start with the great bodies: 197, 198, 826, 1248 and 1288.
- **BC1 for the generated frames only** needs no format change, only a texture and binding of its own. It costs 1.5 to 1.7 dB
  on the 2x frames, invisible at the game's sizes, and saves 8 MiB or doubles the upscaled pool. Reconsider it if that pool
  evicts in scenes of big creatures. Speed is no reason: BC1 encodes 35 to 45 times faster, but the encode is under 3 % of
  an upscale.

**Hues on block-coded creatures.** Mobiles are drawn without a hue today. A full hue survives the blocks (38.04 dB on BC7,
34.05 on BC1, better than the unhued frame). A partial hue does not: it applies to exact greys, and 27.5 % of the grey texels
fail the 5-bit test after BC7, 42.8 % after BC1, while 2.7 to 2.9 % of the coloured ones pass it. No 8-bit tolerance
separates them: 8 still loses 7.5 % of the greys and takes 12.3 % of the others, 16 takes 26.2 %.

## Lossless or blocks, collection by collection

Evaluated 2026-12-24, after the user kept the paperdolls lossless and asked whether other collections should follow, and
again on 2026-12-30, when the user asked for blocks with a stored grey mask because of the upscaled sizes ([measured
below](#blocks-with-a-grey-mask-at-1x-and-2x)). **Decided and built 2026-12-31** ("Okay for your suggestions"): the single
gumps of `gumps_cc` are lossless, and `mobile_anim_cc` stays BC7 with a stored grey mask. A slower BC7 profile for
`tex_art_cc` is still the user's to decide; the other collections stay as they were. Sizes are whole packages at Zstd 19
(the mobiles at 17), lossy as packed before that day, each pair from the same client files. VRAM is worked out from the
code and the pages a view needs, not read from a card.

| Collection | Disk, lossy → lossless | VRAM if lossless | What the blocks lose | Choice |
|---|---|---|---|---|
| `gumps_cc`, single gumps (BC1) | 24.7 → 47.8 MB | none, decoded on the CPU | 28 % of the greys fail the client's 5-bit test; flat greys turn purple, small buttons and icons blur at 1x | **lossless**, built; blocks and a mask after a blending filter are not |
| `mobile_anim_cc`, wearers and equipment (BC7) | 713.6 → about 738 MB (old BC7 settings, see below) | +32 MiB (a second atlas), +96 more under SPAN | 3.8 % of the wearers' greys and 24.8 % of the equipment's fail the 5-bit test: undyed blocks across a hued dress at 1x | **BC7 and a grey mask**, at every scale, built |
| `mobile_anim_cc`, creatures (BC7) | about +194 MB | in the same atlas | 33 % of their few greys (3.7 % of the texels) fail; not visible unhued | **BC7 and a grey mask**, built |
| `tex_art_cc` (BC7 and a grey mask) | 44.1 → 48.8 MB | +52 to 96 MiB in Britain, +120 on a tour of 12 towns, +324 for all of Britannia's graphics | which texels are grey is exact; the level moves by more than one of 32 steps on 1.6 % | proposed: BC7 at the Fast profile, about 49 MB |
| `gumps_ec`, sharing with `gumps_cc` (BC7) | 32.8 → 82.3 MB | none | 5.6 % of the greys fail; no loss seen at 1x | BC7 |
| `tex_art_ec` (BC7) | 39.9 → 56.2 MB | +120 MiB on the same tour | nothing seen at 1x; the client's own art is DXT | BC7 |
| `tex_land_ec` (BC7) | 10.9 → 21.6 MB | up to +96 MiB | nothing seen at 3x; the client's own land is DXT | BC7 |
| `tex_aux_ec` (BC7; lights and maps lossless) | 4.0 → 6.2 MB | +76.5 MiB, always resident | nothing seen at 3x; DXT sources | BC7 |
| `mobile_anim_ec` (BC7 and a hue mask) | 2249 → about 3150 MB | +32 MiB, +96 more under SPAN | the mask is exact; no difference seen at 3x | BC7 |
| `effects_ec` (BC7) | 3.8 → 7.4 MB | nothing draws them | noise in a few glow masks; uncompressed sources | BC7 until something draws them |

**The rule behind the choices:** lossless where a hue needs exact greys and the video memory it costs is nothing or
bounded; blocks where the GPU holds more pages the longer one plays, or where the client's own art is block-compressed.

- **`tex_art_cc` differs from the wearers** because its atlas has no byte budget: it evicts only when it holds every page of
  the package (`art.rs`), so lossless grows by hundreds of MiB in a session. The mobile atlas has a fixed number of pages.
- **A slower BC7 profile helps the Classic art at the same VRAM.** 12 pages, 2233 pictures; the greys are those under the
  mask. The other pages gain little: `tex_art_ec` goes from 95.6 to 96.0 at Fast for 20 % more disk, `tex_land_ec` from 94.0
  to 95.1 for 35 %. The art packers have no option for the profile (`GPU_BC7_QUALITY`), only the mobile ones do.

  | `tex_art_cc` | Disk | Median | 5th percentile | Under 80 | Greys off by more than one step |
  |---|---:|---:|---:|---:|---:|
  | UltraFast, today | 2.10 MB | 76.0 | 54.4 | 60.5 % | 1.43 % |
  | VeryFast | 2.21 | 83.2 | 67.2 | 34.0 % | 0.63 % |
  | Fast | 2.33 | 85.2 | 70.1 | 25.6 % | 0.47 % |
  | Slow | 2.34 | 85.4 | 70.7 | 23.7 % | 0.44 % |
  | lossless | 2.54 | | | | |
- **Wearers and equipment, the other ways,** for the equipment's frames: lossless 166.7 MB, BC7 144.4, BC7 with a grey mask
  161.0 (exact greys, inexact level), palette indices 136.5 (lossless, 8 bits a texel, a new page format and a shader
  path). Lossless needs a pixel format per page and pages of one class; the mobile materials already bind an RGBA8 and a
  BC7 atlas (`draw.rs`). A clip took 2.2 to 2.9 times as long to read, on a busy machine. No tolerance on BC7 colours works:
  8 levels still lose 8.6 % of the equipment's greys and dye 27 % of its coloured texels.
- **A size limit for the gumps** (lossless up to 128x128 texels, +4.1 MB in `gumps_cc`) protects the buttons and icons, but
  87 % of the greys are in the larger gumps.
- **The purple flat greys are the BC1 encoder's doing:** a block of one colour takes the nearest RGB565 colour
  (`block_encode/bc1.wgsl`), so (96,96,96) becomes (99,97,99). Two end points mixed one to two would come within one level;
  worked out, not built.
- **A repack of `gumps_cc` in another format needs `gumps_ec` repacked too:** the shared gumps are checked by a hash.
- **SSIMULACRA2,** median and share under 80: `tex_art_cc` 79.0 and 53 % (weighted by the placed statics 73.2 and 68 %),
  `tex_art_ec` 94.9 and 12 %, `tex_land_ec` 94.0 and none, `tex_aux_ec` 97.8 and none, `effects_ec` 92.6 and 14 %, `gumps_cc`
  78.9 and 54 %, `gumps_ec` 90.1 and 29 %, Classic wearers 86.9 and none, equipment 89.3 and 15 %. Hued without a mask,
  the wearers fall to 58.8 and 90 % by the 5-bit test.
- **The Enhanced sources' own blocks,** stored as they are, would be exact and smaller than BC7 (`tex_art_ec` about 21 to 23 MB,
  `tex_land_ec` about 6, estimated). That is a format change, and a quarter of the art crops do not start on the 4x4 grid.
- **Not measured:** the renderer on both sets, VRAM on a card, and whole lossless packs of the creatures and of
  `mobile_anim_ec` (scaled from a tenth of the bodies).
- **The mobiles' BC7 sizes above are of a package at UltraFast with `minimal` conditioning.** Today's defaults (Fast, no
  conditioning) make it 898.5 MB instead of 713.6, and lose fewer greys: 2.4 % of the wearers', 16.4 % of the equipment's.

### The mask in `mobile_anim_cc`

Built 2026-12-31; the layout is in [UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md). Each page has one entry
`masks/NNNNN.bin` beside it, so a package without masks still reads and the pages keep their bytes.

- **Cost:** 44.1 MB of the whole package (898.5 → 942.7 MB, 4.9 %; 323 MB raw). Of 996,496 frames with a picture, 79.4 %
  need a mask, 4.4 % are grey all over and 16.1 % have no grey. Packing it all takes 133 s with a GPU.
- **Always 1x information:** the bits come from the client's frame before the cleanup filter, repeated under an upscale.
  A texel an upscale adds outside the client's outline has bit 0: 2.3 % of the opaque texels of an `xbr2x` sample.
  Whoever hues the mobiles may prefer to give those the bit of the nearest client texel.
- **For the renderer, which reads none of it yet:** `read_page_grey_masks` goes through every frame record for one page,
  so group the frames by page once. A masked texel takes the rounded mean of its three channels as the shade.

### Blocks with a grey mask, at 1x and 2x

Measured 2026-12-30. The mask is one bit a texel: this texel is a grey the hue may dye. MB of 10^6 bytes; the gumps are the 3397
single ones of the unpatched client (Zstd 19), the mobiles all 8 wearers and every tenth equipment body (64 bodies, 94,245
frames, Zstd 17, BC7 Fast). The gumps' BC7 is without the field split, so perhaps 8 % high.

| | 1x | `mmpx2x` | `xbr2x` | `lanczos3-2x` | SPAN 2x |
|---|---:|---:|---:|---:|---:|
| Gumps, lossless | 37.8 | 51.3 | 147.3 | 399.4 | |
| Gumps, BC1 and mask | 20.0 | 44.7 | 59.2 | 65.1 | |
| Gumps, BC7 and mask | 36.9 | 68.2 | 109.0 | 145.5 | |
| Mobiles, lossless | 35.2 | 47.7 | 140.2 | 392.2 | 380.3 |
| Mobiles, BC7 and mask | 36.4 | 62.4 | 108.7 | 155.9 | 141.6 |
| Mobiles, palette indices | 29.1 | 41.8 | most clips over 255 colours | none fit | none fit |
| Greys a **lossless** page loses: gumps | 0 | 0.4 % | 4.8 % | 14.7 % | |
| the same: wearers / equipment | 0 | 0.03 / 0.2 % | 1.0 / 5.1 % | 2.3 / 14.6 % | 19.8 / 28.2 % |

- **A filter that blends destroys greys by itself,** so its frames need the mask even when lossless. Hued SPAN frames of
  wearers and equipment score a median SSIMULACRA2 of 33 and 68 lossless without a mask, 92 and 92 as BC7 with it. The same goes
  for the 2x frames the renderer makes at run time.
- **With the mask, hued BC7 is as good as unhued BC7.** Hued medians of wearers and equipment: 92.0 and 89.2 at 1x (16 % of the
  equipment under 80), 90 to 96 at 2x with every filter (at most 1.8 % under 80). Hued BC1 gumps: 77.5 at 1x, 76.5 to 81.6 at 2x.
- **The 1x mask serves every scale:** a texel takes the bit of the source texel it lies over. It costs 1.3 MB for the gumps and
  3.3 for the mobile sample, a tenth of the latter's 1x BC7, and an eighth of a BC7 page in VRAM. After `mmpx`, which copies colours from
  neighbours, about 1 % of the bits disagree with the texel's own colour.
- **Storing the exact 5-bit shade too isn't worth it:** +0 to 0.5 points for the gumps, +0.4 to 3 for the mobiles, for 8.4 MB
  more on the 1x mobile sample.
- **Snapping an upscaled picture to its source colours doesn't replace the mask** (`palette-snap-strict` after `lanczos3-2x`):
  lossless falls to 100.2 MB, but 1.7 % of the wearers' and 9.3 % of the equipment's greys are still lost.
- **For the mobiles this favours BC7 with a mask at every scale:** about the disk size of lossless at 1x, two fifths of
  it with `lanczos3-2x` or SPAN frames, no second atlas and no pixel format per page.
- **Read the shade as the rounded mean of the three channels:** exact on 72 % of BC1's masked texels and 90 % of BC7's at 1x
  (gumps). Cutting off the low bits gives 54 % on BC1.
- **Not measured:** RIFE in-betweens (their mask has to be warped with them), SPAN frames in BC1, quality at 4x, and the
  renderer, which hues neither mobiles nor single gumps today.

### What BC1 still loses with the mask

Measured 2026-12-31, when the user asked whether the gumps still show artifacts and to try BC1 with the mask on Classic
animations. **The mask cures the tint of the greys and their hueing; it can't cure a block that mixes colours.** An image model
judged the shuffled pairs; no person has.

**Gumps** (3393 single ones, no hue unless said):

| Zoom | Lossless picked in shuffled pairs | Gumps with a spot over the visible threshold |
|---|---|---|
| 1x | 61 of 143, guessing | 0.7 % |
| 2x | 29 of 52 | 7.8 % |
| 3x | 86 of 128 | 16.7 % |

- The pairs show each gump's worst spot. The threshold is an eye-filtered CIEDE2000 over an 8x8 window (8, 7.5 and 7),
  set from those looks; about half the gumps just over it really show something.
- **What shows is colour:** the paperdoll's blue buttons (2010), gem buttons (2103, 2224), the icons of Character Status
  (10860), a blue sign on brown (40040). Blocks with several hues are 7 % of the texels and 52 % of those off by more than
  10. Spell icons, stone, books and most containers are clean.
- The greys keep their lightness error, about as large as the coloured texels'. With hue 33 their mean CIEDE2000 falls from
  8.5 to 0.6, and the gumps over the threshold at 3x from 1824 to 496 of 2716.
- **It is the format more than the encoder.** A near-optimal search that knows the mask takes 14 % off the squared error and
  leaves 445 gumps over the threshold at 3x instead of 566. `--bc-encode-device cpu` takes off 11 % at the same size.

**Classic animations** (8 wearers, 55 worn items, 26 creatures; 103,122 frames, 121 pages):

| | Lossless | BC7 and mask | BC1 and mask |
|---|---:|---:|---:|
| Whole `mobile_anim_cc`, estimated from the sample | 954 MB | 929 MB | 530 MB |
| Hued median at 1x: wearers / worn / creatures | 100 | 92.0 / 89.9 / 91.6 | 84.7 / 84.1 / 83.1 |
| the same without the mask | | 67.3 / 73.6 / 78.3 | 30.9 / 67.6 / 74.0 |
| Hued median, `mmpx2x` | 100 | 96 / 96 / 95 | 88.9 / 89.4 / 88.0 |
| Hued median, `lanczos3-2x` | 100 | 90 / 90 / 91 | 70.4 / 66.5 / 72.8 |
| Unchanged texels that jump over 16 levels between frames | 0 | 1.5 % | 8.9 % |

- **Stills of the 1x art can't be told apart** shown at 1x and 2x (86 of 164 picked right); at 4x the tiger's face, gold
  trim and small worn items lose colour. Nobody has judged the flicker in motion: the creatures with the most are 1404,
  1254 (tiger), 21 (giant serpent) and `anim3`'s 202.
- **BC1 doesn't suit filters that blend:** its alpha is one bit, so the soft outline of `lanczos3-2x` (26 to 54 % of the
  drawn texels) becomes a hard pixel edge.
- The CPU encoder gives +0.5 to 0.6 dB, about a point, and 7.6 % instead of 8.9 % of jumps, at the same size.
- The VRAM gain stays small and BC1 pages still need a format change
  ([above](#bc1-for-the-classic-creatures)): the frame atlas has a fixed size.

## Atmosphere maps and light textures

**They stay lossless** (the user, 2026-11-22), whatever format the rest of `tex_aux_ec.uddp` takes: the day, night and
night-sight maps (entries 20 to 22 of `TerrainTexture.uop`; the renderer samples only the night map) and the light textures.

- **BC7 would gain little:** 52 KiB of a 6 MB package. The night map itself grows from 18.7 to 19.7 KiB. VRAM changes only if
  the renderer uploads the blocks, which it decodes today: 5.6 of the lights' 7.5 MiB (30 layers of 256 KiB) and 192 KiB for
  the night map.
- **It would tint the night.** The night map is near black and the composite scales it by four; BC7 moves its mean from
  (3.21, 4.41, 39.22) to (3.86, 4.94, 39.42), 20 % more red and 12 % more green, with the CPU encoder. The ISPC
  kernels move it much less (68.6 against 51.3 dB) but store the map in 28.0 KiB. The lights stay within 4.6 levels. On
  screen none of it shows: at most 0.013 % of the pixels differ by more than 4 levels.
- **BC4 and BC5 do not fit:** up to 48 levels of error on the lights, whose core and rim differ in colour.
- **An exact smaller copy exists:** the client ships the lights as DXT5 and the maps as DXT1, without mips, so storing its own
  blocks would lose nothing. `PagePixelFormat` has only RGBA8888 and BC7, so that is a format change.
- The 55 `light.mul` lights of `world_lights.uddp` are lossless too: Zstd stores them smaller (328.0 KiB) than BC4 (382.3).

## Reproducing

[`atlas_page_compression/`](atlas_page_compression/) is a standalone crate that reads its pages from a package folder. Most
bins need lossless packages (`--raw --zstd=9`; the mobile animations as RGBA8888). Each source file's header has the full
usage.

```sh
cd docs/agent_notes/atlas_page_compression
CARGO_TARGET_DIR=/path/to/scratch cargo run --release --bin <bin> -- <arguments>
```

| Bin | What it measures |
|---|---|
| `atlas-page-compression-bench <dir>` | every codec, and the 128-row strips |
| `strip_levels <dir>` | levels and codecs in strips |
| `block_pages <dir> [lanczos\|mmpx] [ec\|cc\|both]` | the BC1 and BC7 pages |
| `upscaled_pages <dir> [ec\|cc\|both] [all\|bc1]` | the pages at 1× to 4×; `bc1` adds BC1 with RDO |
| `anim_rdo <dir> <cc\|ec> <pages> [λ,...] [look-back,...] [stats\|parallel]` | the CPU RDO; `ANIM_RDO_SIMD=scalar\|avx2\|avx512` caps the instruction set |
| `rdo_gpu <dir> <cc\|ec> <pages> <λ,...> <look-back,...>` | the GPU RDO against the CPU's |
| `bc7_gpu <dir> <set> <pages> [profile,...]` | the GPU BC7 encode against the CPU's; its modes: `compare` (two packages by id), `stats`, `variants`, `fields`, `profile` (kernel and transfer times), `digest` (compares two builds of the kernels). `BC7_GPU_ZSTD` sets the level |
| `classic_formats <dir> <mobile_cc\|art_cc\|mobile_ec> <pages>` | the Classic formats; its modes `texels`, `palettes` and `split` |
| `classic_span psnr\|rife\|rife-rank\|rife-dump\|frames ...` | BC7 through SPAN and RIFE; `classic_span_sheets.py` and `classic_rife_sheets.py` draw the pictures |
| `classic_big survey\|quality\|rife\|dump\|runtime-time ...` | BC1 for the creatures; `classic_big_sheets.py` draws the pictures. `CLASSIC_BIG_RUNTIME=bc1-gpu` makes the runtime encode BC1 |
| `aux_maps <dir> [<dump dir>]` | the atmosphere maps and lights in every format |
| `aux_bc7_variant <tex_aux_ec.uddp> <output> reserved\|array\|all` | writes the package copy for the on-screen check |

- An empty `MESA_SHADER_CACHE_DIR` gives cold compile times.
- The large bodies of the BC1 study were `9,10,11,12,59,61,62,63,197,198,826,1248,1288,735,1404,1400`, 6 SPAN frames each and
  RIFE `2 4`; its sample was `sample:40`.
- [`compare_strides.py`](atlas_page_compression/compare_strides.py) joins the strides exported from two packages and prints
  how far they differ. BC7 moved the measured strides by 0.81 % (Classic) and 1.24 % (Enhanced) at the median without a
  bias; only clips whose facings disagree jumped (Classic body 875 action 0 from 0.54 to 0.29 tiles).
