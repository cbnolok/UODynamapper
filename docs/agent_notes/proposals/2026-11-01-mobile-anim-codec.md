# Mobile animation storage: the codec study

What every way of storing the mobile animations costs on disk, in decode time and in VRAM, measured from 2026-11-01 to
2026-11-19 on every body of both clients. The layout the study recommended (indexed frames, lossless, one Zstd stream
per action and direction) was **not built**. Since 2026-11-22 the packages hold BC7 atlas pages by default, or RGBA8888
pages when packed lossless; [UDDP_FORMATS.md](../../dev_wiki/UDDP_FORMATS.md) owns that format and [the requirements
note](../uddp_anim_format_requirements.md) the needs and the decisions. Read this before trying another codec: the [dead
ends](#dead-ends) are listed with their figures.

"fix C" in the tables is the BC7 encoder the repository has today
([bc7_alpha_plane_search.md](../bc7_alpha_plane_search.md)).

## The harness

`lib/udd-conv/tests/integration/mobile_anim_codec.rs` (`#[ignore]`) reads every body of two client folders, keeps
everything in memory, and checks each lossless candidate by decoding it back.

```sh
UO_CC_CLIENT_DIR=<Classic client> UO_EC_CLIENT_DIR=<Enhanced client> \
  cargo test --release -p udd-conv --test integration mobile_anim_codec:: -- --ignored --nocapture
```

| Variable (`MOBILE_ANIM_CODEC_`...) | What it does |
|---|---|
| `PASSES` | `sizes`, `timing`, `upscale`, `shrink`, comma-separated |
| `STRIDE=n` | every n-th body only |
| `SHRINK_PARTS`, `SHRINK_STRIDE`, `SHRINK_ONLY`, `SHRINK_TIME=1` | the parts of `shrink`, their sample, a filter by candidate name, timings too |
| `SHRINK_CROWD_SCENARIOS`, `SHRINK_CROWD_PAIRS`, `SHRINK_CROWD_NO_BC7` | the crowds of the decode timings |
| `SHRINK_QUALITY_CLIENT`, `SHRINK_UPSCALE_BODIES`, `QW_CLIENT`, `QC_LAMBDA`, `QD_STRIPS_ONLY` | narrow the lossy parts |
| `TINY_ONLY`, `TK_CLASS_PIXELS` | narrow the parts by stream size and by class |
| `TM_CROWD=creatures,npcs,pieces`, `TM_UPSCALE=2\|3\|4` | the crowded area of part `tm`, and its art upscaled |
| `DUMP_DIR` | part `qd` writes the streams `udd-gpu-cost` reads |
| `PREVIEW_DIR` | crops to judge by eye |

The heads of `mobile_anim_codec/shrink.rs` and `shrink/tiny.rs` name the parts.

- Run one job at a time under an 18 GB memory cap; one job was stopped by its watchdog.
- Compare a row only with the zstd 19 row of its own run. Runs differ by up to about 5 %, so smaller gaps are ties.
- The timing pass prints the CPU's boost and energy preference and discards its figures if they change. Boost on is
  about 2.55 times faster (one map chunk: 3.4 µs against 8.67).
- The runs of etc2comp, astcenc, Basis Universal and ISPC used scratch tools that are not in the repository.

## The data

| | Classic | Enhanced |
|---|---:|---:|
| Bodies, frames | 1022, 996,620 | 926, 1,572,711 |
| Trimmed pixels, of them opaque | 2419 Mpx, 929.9 | 4917 Mpx, 1840.2 |
| Streams per (action, direction) | 138,426 | 158,133 |
| Shipped client files | 1235.0 MB, 1060.3 of them referenced | 1984.5 MB |
| BC7 pack of 2026-11-01 | 856.6 MB | 1987.9 MB |

The line every row is held to is the user's: 300 new actions drawable in about 250 ms on 4 threads. The crowd that
decides is 300 (body, action) pairs of creatures, 105.6 / 216.6 Mpx (Classic / Enhanced). 300 pairs drawn evenly are
mostly equipment, 27.1 / 49.9 Mpx, and flatter every candidate. The 300 largest pairs are 917.9 / 1231.1 Mpx.

## Results

### Lossless, every body

One stream per (action, direction). "Pointers" stores a stream that repeats another as a pointer to it. Times are decode
only, the creature crowd on 4 threads with all five directions / only the direction each creature faces.

| Row | Disk MB | With pointers | Decode ms |
|---|---:|---:|---:|
| Classic, plain rectangle, zstd 19 | 761.1 | | 38.7 / 7.7 |
| Classic, row spans, zstd 19 | 733.4 | 706.5 | 37.0 / 7.5 |
| Classic, row spans, best dictionary per body | 711.1 | 692.3 | 39.3 / 9.2 |
| Classic, row spans, LZ4 HC | 888.4 | | 12.6 / 2.7 |
| Enhanced, plain rectangle, zstd 19 | 2013.8 | | 120.1 / 23.3 |
| Enhanced, both planes in row spans, zstd 19 | 1881.1 | 1869.6 | 100.3 / 20.5 |
| Enhanced, painted pixels + coverage spans, zstd 19 | 1819.9 | 1808.7 | 129.0 / 26.3 |
| Enhanced, a coder per class of body | 1761.7 | | 232.3 / 57.7 |
| Enhanced, coverage as tANS everywhere | 1718.2 | | about 590, fails |
| Enhanced, both planes in row spans, LZ4 HC | 2268.0 | | 36.4 / 7.5 |

- **Whole-body streams** are smaller, 677.4 / 1950.8 MB, but fail the line: the largest body alone takes up to 197 / 363
  ms.
- **The floor is spatial detail.** The index plane at zstd 19 is 5.66 (Classic) and 6.89 (Enhanced) bits per opaque
  pixel. It is not palette noise: pixels that never change take only 4–5 % of the bits (about 20 % in idle actions), and
  the rest is about 6 bits of fine detail per pixel.
- **The median crowded area** (20 creatures and 80 equipment pieces) with the largest creatures takes 27.5 ms (Classic)
  and 47.6 ms (Enhanced) on 4 threads with zstd 19, five directions. With 30 creatures and 20 players in 15 pieces each
  it takes 37.1 / 63.9 ms.
- **Upscaled frames:** zstd 19 loads that busier area in time up to 3x. At 4x the wall is memory, not the codec: the
  largest Enhanced creatures' five directions hold 5.0 GB as indexed frames.

### Block formats

Disk at zstd 19, quality as SSIMULACRA2 on body mosaics. A sampled row covers every 10th body, scaled to the whole set.

| Row | Disk MB | Median / p5 / min | Bodies at 80 or more | VRAM MB, whole set |
|---|---:|---:|---:|---:|
| Classic BC1 | 514.2 | 82.90 / 63.85 / 41.97 | 695 of 1022 | 1258.7 |
| Classic BC1, block reuse λ 1 (sampled) | 445.8 | 81.05 | | 1258.7 |
| Classic BC3 (sampled) | 583.9 | 83.25 | | 2517.5 |
| Classic BC7, fix C | 918.4 | 87.51 / 63.77 / 38.67 | 782 | 2517.5 |
| Classic BC7, fix C, RDO 1 | 823.2 | 80.20 / 60.25 / 37.57 | 534 | 2517.5 |
| Enhanced BC1 | 929.5 | 73.75 / 52.00 / −47.93 | 170 of 926 | 2553.2 |
| Enhanced BC3 | 1463.1 | 81.72 / 63.38 / 43.12 | 585 | 5106.4 |
| Enhanced BC3 + colour under transparent pixels | 1539.0 | 84.52 / 66.43 / 46.73 | 722 | 5106.4 |
| Enhanced BC7, fix C | 1900.7 | 85.40 / 64.34 / 43.84 | 712 | 5106.4 |
| Enhanced BC7, fix C + colour | 1990.6 | 87.14 / 67.86 / 47.72 | 756 | 5106.4 |
| Enhanced BC7, fix C, RDO 1 | 1728.9 | 81.03 / 62.05 / 42.09 | 558 | 5106.4 |
| ETC2 RGB8A1, Classic / Enhanced (sampled) | 517.3 / 926.9 | 74.05 / 71.63 | | as BC1 |
| ASTC 4×4 (sampled) | 1022.2 / 2128.9 | 90.41 / 87.62 | | as BC7 |
| ASTC 6×6 (sampled) | 525.6 / 1065.0 | 75.28 / 73.08 | | |
| ASTC 8×8 (sampled) | 313.5 / 649.7 | 59.86 / 57.59 | | |

- **BC1 cannot hold Enhanced frames:** its one-bit alpha drops 10.361 % of the painted pixels.
- **BC3 against BC7 on Enhanced:** closer edges (0.211 levels of error against 0.628), worse colour (29.76 dB against
  31.34).
- **Phones:** ASTC 4×4 is the only phone format at 80 or more. ASTC 6×6 is below BC1 in every class, against Arm's
  published gain of about 1.5 dB.
- **Basis Universal:** no row is both smaller and better than the plain format beside it. Its BC1 target has no alpha,
  and only that one (Classic, ETC1S) passes the creature crowd with five directions.
- **Hue:** a block format breaks exact greys, so partial hue on a block-coded body is approximate. After BC1, 84.31 % of
  Classic's grey pixels are no longer exactly grey, and a shader cannot tell them from colour without a mask.

### VRAM and load unit

- The whole set takes 2419 MB as R8 (Classic) and 9834 MB as RG8 (Enhanced).
- Loading only the faced direction takes a fifth of the pixels, and does more than any format.
- **Whole atlas pages are a bad unit to keep resident:** 3.0 MB of a dressed crowd's Enhanced frames hold 804 MB of
  pages. The packer itself wasted 26.5 % of the used page area; the rest is transparent space inside the frames.
- A dynamic allocator wastes about 15 %: guillotiere filled 86.6 % of its pages, a shelf packer 82.4 %.

## 15. GPU cost

Ratios on one Radeon 880M, headless, through `udd-gpu-cost` (`tools/udd-devtools-cli`). No low-end, Mali or Apple GPU
and no PCIe upload was measured.

| Compared | Cost |
|---|---|
| Filtering indexed frames in the shader | 1.43–1.57 × BC7 |
| The same from row spans in linear memory | 1.84–2.13 × BC7 |
| RGBA8 | 1.27–1.69 × BC7 |
| Hue read at every filter tap | 1.62–1.64 × a plain index draw; 1.10–1.15 × when the palette row is hued in advance |
| One upload per frame instead of one per load | 4–11 × slower: 2852 small writes took 30.16 ms, one write of a larger atlas 7.66 ms |
| One shader with a format branch | level with a pipeline per format when most sprites take the costly path; 8–26 % slower when all take the cheap one |

The art shader took 7754 instructions and 56 VGPRs. A scratch rewrite with the billboards alone took 2549 and 40.

## Map and statics chunk decode

What one map or statics chunk of a UDDP package costs, warm, read through `UddpReader` from an mmap, boost off, energy
preference `power`. There are 28,673 map chunks (117.9 MB decoded, 4.1 KB each) and 28,672 statics chunks (23.7 MB, 0.8
KB).

| Package | Codec | Size MB | Sequential µs | Random µs | Decoded MB/s |
|---|---|---:|---:|---:|---:|
| map0 | installed (size of zstd 19) | 15.94 | 8.67 | 9.03 | 474 |
| map0 | zstd 7 | 17.74 | 8.25 | 8.63 | 498 |
| map0 | lz4 | 58.35 | 5.30 | 5.72 | 776 |
| statics0 | installed (size of zstd 7) | 8.44 | 3.28 | 3.34 | 252 |
| statics0 | zstd 19 | 8.15 | 3.57 | 3.70 | 232 |
| statics0 | lz4 | 16.96 | 0.87 | 0.90 | 950 |

## Dead ends

Lossless unless marked. Two figures are Classic / Enhanced. Repeat one only with a new reason.

| Idea | Result |
|---|---|
| 8×8 blocks copied from the previous frame | 0.5 % larger: an exact shift fits 3 % of Classic's blocks, under 1 % of Enhanced's |
| Difference from the previous frame | 14–55 % larger: limbs move, frames are redrawn, not shifted |
| Block motion with vectors | −4.8 % / −7.8 %, but 176–239 ms on the uniform crowd, and it fails creatures |
| Exact reference frames, mirrors included | only 17–21 % of pixels match the best reference |
| The stand action as reference for the others | nothing over one stream per action (Classic 73.93 against 73.91 MB, Enhanced 157.31 against 155.14) |
| One solid stream over all bodies, `--long=31` | ×0.990 / ×0.995, the upper bound of any sharing between bodies |
| Zstd dictionaries trained over bodies | ×1.025 / ×1.012 (Classic, 112 / 1024 KiB), ×1.005 / ×1.003 (Enhanced) |
| Equipment sharing the wearer's shape | ×0.99 or no gain |
| Classic UOP frames coded against Enhanced's | +38.5 % / +11.8 %: different renders, 0 % share a shape |
| zstd 22, long-distance matching | at most 1 % and under 1 % smaller |
| xz | ×0.938 / ×0.970 at 56–60 MB/s |
| brotli | 0.94–0.96×, about 130 MB/s |
| WebP lossless, JPEG XL lossless | WebP ×1.010 / ×0.969 at best, at about 100 MB/s; JPEG XL larger, 5–11 MB/s |
| Palette sorted by luma or colour | nothing for zstd; with a predictor and an entropy coder it fails the creature crowd (305–920 ms) |
| Rank coding with rANS | the smallest lossless result, about 712 / 1597 MB, at 12 / 24 MB/s: 580 / 1010 ms on the uniform crowd |
| tANS on split streams | the size of zstd, and slower |
| Scanline runs + tANS | +9.7 % / +13.7 % |
| Dictionary of 4×4 patches | +11.8 % / +20.9 % on the index plane |
| Master palette per body, XOR with the previous frame | +24.0 % / +13.9 % |
| Enhanced at 8 bits a pixel | under 1 % of bodies fit 255 (index, coverage) pairs |
| A coder per stream size | no size bucket flips a result; per class it saves nothing on Classic, 2.4 % on Enhanced |
| Splitting a frame's box at empty rows and columns | no change in bytes; under 1.5 MB of a town's atlas |
| LZ4 HC with a dictionary | ×0.958 / ×0.971 at best. Decodes 16–44 % slower from a buffer of its own, 0–6 % when the dictionary lies right before the output (`lz4.c`'s prefix path). Level 12 decodes as fast as 9 |
| R8 index + BC4 coverage | not lossless: 7.61 % of the coverage blocks |
| Near-lossless index, threshold 8 (lossy) | −11 % / −20 % at a median of 88.4 / 91.1, worst body 72.4 / 80.7 |
| Near colours merged in each palette, up to 8 (lossy) | −21 % / −22 % of the index plane at a median of 89.2 / 91.9, worst body 59.1 / 73.1; over half the pixels change |
| Coverage in 8 or 4 levels (lossy) | −18 % and −36 % of that plane; the median falls to 94.3 and 88.5, the worst body to 33 and −26 |
| AV1 4:4:4, CRF 30 (lossy) | 0.68 / 0.57 × BC7 at 84–86, but under 2 % of pixels keep their colour, and about 0.9 s on the uniform crowd |
| Half the frames, rebuilt by stored motion vectors (lossy) | ×0.6 the size at a median of 80.6; limbs and tails tear. The user keeps all frames (2026-11-04) |
| BC7 encoding on the CPU at load | 22–23 Mpx/s a thread, 19–43 × the decode time (the GPU does it now) |
| Upscaled frames as lossless RGBA8 | at best 1.34 / 1.60 × BC7 at 2x |
| xBRZ on indexed frames | adds 13–43 % new colours; MMPX adds none and costs 1.48 / 1.38 × the 1x size |

## What the Enhanced client does

It loads animations synchronously on its main thread and inflates whole entries: a median of 0.1–4 ms and at most 57 ms.
That is the stutter the format must avoid. The trace is
[uosa_anim_loading.md](../../client_research/ghidra-ec-anim-loading/results/uosa_anim_loading.md).
