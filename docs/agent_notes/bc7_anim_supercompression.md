# BC7 animation pages: lossless supercompression and lossy levels

How the BC7 pages of the mobile animation packages are made smaller, what the game pays to read them, and what was tried
and lost. Today, by default:

| Step | Default | Options | Since |
|---|---|---|---|
| Encode | GPU, Fast | `--bc7-quality ultrafast\|veryfast\|fast` | 2026-11-28 |
| Conditioning of the blocks | none (`lossless`) | `--bc7-lossy lossless\|minimal\|slight\|moderate` | 2026-11-28 |
| Page coding | BC7 fields split, one Zstd 17 frame (codec 4) | `--page-coding fields-zstd\|fields-lz4hc\|zstd`, `--zstd=LEVEL` | 2026-11-26 |
| Reader | joins only a clip's blocks, from a cache of 6 pages | | 2026-11-26 |

The split with Zstd 17 makes the packages about 8.3 % (Classic) and 7.4 % (Enhanced) smaller than plain Zstd 9, for the
same blocks. The page codec of the other packages is in [`atlas_page_compression.md`](atlas_page_compression.md).

`udd-bc7-supercompress` (`tools/udd-devtools-cli/src/bin/bc7_supercompress/`) took every measurement here, on a Ryzen AI
9 365 (20 threads). Percentages compare sizes with the same pages at plain Zstd 9, unless a table says otherwise.

## The pages

- **The page is what the game reads.** A clip (body, action, direction) touches 1.28 pages on average in Classic (at
  most 5) and 1.02 in Enhanced (at most 4). A page serves 21 (Classic) and 54 (Enhanced) clips at the median. That is
  why a decoded page is worth keeping.
- **61 % (Classic) and 63 % (Enhanced) of the blocks are fully transparent,** and all of them are the same 16 bytes.
- **Most bytes belong to few, large bodies.** Stored bytes by the body's largest frame side:

| Largest side | Classic bodies | Share | Enhanced bodies | Share |
|---|---:|---:|---:|---:|
| ≤ 96 px | 517 | 22.4 % | 632 | 24.9 % |
| 97–192 px | 138 | 19.7 % | 212 | 19.9 % |
| 193–384 px | 64 | 29.5 % | 128 | 34.4 % |
| > 384 px | 20 | 28.4 % | 27 | 20.8 % |

## The field split

`udd_container::bc7_fields` writes a map of the blocks' modes, then for each mode the bits between the mode bits and the
indices (partition, rotation, selector, endpoints, p-bits), then each mode's index bits, every record padded to bytes.
It is exactly reversible, and the codec's inverse checks the map, the lengths and the padding. Every page of both
packages:

| Method | Classic | Enhanced | Encode thread-s (C / E) |
|---|---:|---:|---:|
| plain Zstd 9 | 815.70 MiB | 1970.03 MiB | 81 / 167 |
| plain Zstd 19 | −3.61 % | −2.82 % | 1488 / 2988 |
| blocks grouped by mode, Zstd 9 | −2.65 % | −2.46 % | 92 / 181 |
| fields, Zstd 9 | −4.35 % | −3.99 % | 94 / 191 |
| **fields, Zstd 19** | **−8.84 %** | **−8.04 %** | 1581 / 3092 |
| fields, LZ4 HC 12 | +4.8 % | +4.8 % | |
| plain LZ4 HC 12 | +18.95 % | +16.83 % | 590 (C) |

**The inverse is the cost, so the reader never runs it on a whole page.** It takes 2.3 to 2.5 ms a page, about 9 ns a
block, as much as the Zstd decode. `FieldsPage` joins only the blocks of a clip's frames instead: a human's clip takes
1.76 ms with fields and Zstd 9, against 3.42 with the whole-page inverse and 1.58 at plain Zstd 9.

- **Counting the mode map was the cost of that join.** One pass per mode took 1.17 ms of 1.28. Byte counters 32 lanes
  wide (`COUNT_LANES`) take 0.12 ms, and the whole join 0.17 ms.
- **A table-driven inverse without the branch on the mode was 50 % slower:** a page's modes come in runs that the branch
  predicts.

### Adopted (2026-11-26)

The user's words: "okay for the codec 4", "okay for zstd 19 where its compression ratio/decompression time makes sense.
I'd keep lz4 hc support for now", "okay for the decoded-page cache, the smallest it makes sense". Then, the same day, on
the level: "you can keep 17 then, if the extra time is halved for only a little less compression efficiency".

- **Codec 4** (`Bc7FieldsZstd`) is the split and one Zstd frame; **codec 5** (`Bc7FieldsLz4Hc`) the split and one LZ4 HC
  block. The codec's high bit is Meta32 bit 17 ([`UDDP_FORMATS.md`](../dev_wiki/UDDP_FORMATS.md)).
- **Level 17** keeps most of level 19's gain for about half its extra time. Full packs at level 19 took 128 s (Classic)
  and 342 s (Enhanced) against 56 and 147 at Zstd 9, and saved 8.72 and 7.79 %. On every 8th page:

| Split at Zstd level | Classic | Encode thread-s | Enhanced | Encode thread-s |
|---|---:|---:|---:|---:|
| plain Zstd 9 | 0 | 12.0 | 0 | 23.7 |
| 9 | −4.36 % | 11.2 | −3.95 % | 24.0 |
| 15 | −5.36 % | 48.3 | −4.41 % | 96.9 |
| **17** | **−8.30 %** | **84.6** | **−7.40 %** | **165.7** |
| 18 | −8.45 % | 109.8 | −7.68 % | 222.2 |
| 19 | −8.83 % | 179.0 | −8.04 % | 366.0 |

- **The cache holds 6 pages** (`MOBILE_PAGE_CACHE_PAGES`, at most 27 MiB), shared by the loader's workers, which wait
  for a page another one is decoding. Page decodes of a crowd of 34 mobiles, all eight directions:

| Crowd | No cache | 2 pages | 4 | 6 | 8 | 16 |
|---|---:|---:|---:|---:|---:|---:|
| Classic, random bodies | 766 | 340 | 335 | 332 | 332 | 332 |
| Enhanced, random bodies | 804 | 457 | 455 | 455 | 455 | 447 |
| Enhanced, people | 49 | 30 | 6 | 5 | 5 | 5 |

Time until the last of the 34 mobiles has its faced movement set, with the pages in the OS cache. `crowd` replays the
loader's order on 4 workers with each page's measured decode time (medians of 20 crowds, a loaded machine, split at
level 19):

| Crowd | Zstd 9, no cache (before) | Zstd 9, 6 pages | Split per clip, 6 pages (now) |
|---|---:|---:|---:|
| Classic random | 74.9 ms | 56.5 ms | 75.1 ms |
| Enhanced random | 85.8 | 70.3 | 90.7 |
| Classic people | 42.9 | 3.7 | 5.8 |
| Enhanced people | 44.3 | 8.1 | 13.3 |

**Codec 5 is the fast option.** Joined per clip it decodes a crowd 2.4 times as fast as plain Zstd 9, as fast as plain
LZ4 HC, for +4.8 % instead of +19.0 and +16.8 %. With the package cold on disk the drive is the limit and the gain is
smaller.

## Lossy levels

### Adopted: lossy levels (2026-11-27)

The user took three levels: `minimal` "decent compression and best quality with minimal loss (default, suggested)",
`slight` "slight quality loss", `moderate` "moderate quality loss". **The default went back to `lossless` on
2026-11-28** (the user), because `minimal` causes about a third of the washed blocks on the Enhanced hooves that SPAN 2x
shows ([`mobile_animation_motion.md`](mobile_animation_motion.md), "Pale patches on the hooves at SPAN 2x"); the rest is
the encoder's.

Whole packages at the GPU's Fast, against `lossless` (2026-12-03):

| Level | Chain | Classic | Enhanced |
|---|---|---:|---:|
| `lossless` | none | 856.92 MiB | 2144.90 MiB |
| `minimal` | `fields:30:3` | 779.71 (−9.01 %) | 1976.15 (−7.87 %) |
| `slight` | `coarse:2:2+zrdo:30:4.5` | 743.94 (−13.18 %) | 1884.28 (−12.15 %) |
| `moderate` | `coarse:2:4+zrdo:100:6` | 675.42 (−21.18 %) | 1754.99 (−18.18 %) |

On the CPU encode the levels save about the same shares: from 768.83 and 1890.17 MiB, 9.61, 13.94 and 21.43 % (Classic)
and 6.69, 11.80 and 17.86 % (Enhanced), with `slight`'s older bound of 3.

- **Every level keeps the alpha of the plain encode**, so silhouettes move no further than the encode moved them. The
  format and the readers do not change either.
- **Only 1x BC7 pages are conditioned.** `--raw` refuses a lossy level, and the 2x pages of `--prescale` are left alone.
- **The time:** 0.59 to 0.64 thread-seconds a page, which adds about 215 to 230 s to the Enhanced pack (345 s
  `lossless`).

Error under SPAN 2x against the client's own frame (the patch error, a 9x9 low-pass of the difference):

| Enhanced package | MiB | Daemon standing | Daemon walking | Dragon | Ettin | Ogre |
|---|---:|---:|---:|---:|---:|---:|
| Fast, `lossless` | 2144.90 | 0.78 | 0.92 | 2.58 | 1.08 | 0.68 |
| Fast, `minimal` | 1976.15 | 1.24 | 1.30 | 2.64 | 1.38 | 1.25 |
| Fast, `slight` | 1884.28 | 1.69 | 1.58 | 2.76 | 1.72 | 1.76 |
| Fast, `moderate` | 1754.99 | 2.49 | 2.36 | 3.16 | 2.30 | 2.32 |
| CPU, `minimal` | 1753.56 | 1.68 | 1.84 | 3.36 | 1.62 | 1.48 |
| UltraFast, `minimal` | 1753.04 | 1.78 | 1.93 | 3.18 | 1.63 | 1.66 |

**At the size of an UltraFast pack with `minimal`, Fast with `moderate` is the worse trade.** Fast with `slight`
measures about as the CPU encode with `minimal`.

### Adopted: encode quality (2026-11-28)

The user approved Fast for the mobile animation packers (`MOBILE_ANIM_BC7_QUALITY`), for the same washed blocks. Every
other packer keeps UltraFast. The CPU encoder has one search, about UltraFast's, and ignores `--bc7-quality`.

- **Size:** the Enhanced pack is 13.5 % larger than the CPU's lossless one. On 32 of its pages Fast is 14.7 % over
  UltraFast and VeryFast 6.2 %.
- **Time:** 0.050 s a page on the GPU against 0.006 s at UltraFast, about 110 s over the pack.
- **Gain:** Fast takes a sixth (the ettin) to two fifths (the dragon) off UltraFast's patch error under SPAN 2x.

### Every BC7 mode (2026-12-03)

The conditioning first reached modes 4 to 6 only. Fast writes modes 1, 3 and 7 for 55 % of the visible blocks, so
`minimal` saved 0.53 % there. The steps now take every mode, by one table of layouts (`bc7::block_fields`), with no copy
of a step per mode.

| Encoder | Modes it writes |
|---|---|
| CPU (`AnalyticalWide`), GPU UltraFast | 4, 5, 6 |
| GPU VeryFast | 4, 5, 6, 7 |
| GPU Fast | 1, 3, 4, 5, 6, 7 |
| GPU Basic | 0, 1, 3, 4, 5, 6, 7 |
| GPU Slow | 0 to 7 |

What the choices were worth, on every 25th page of the Fast `lossless` package (size, PSNR over the visible texels):

| Choice | Effect | Taken |
|---|---|---|
| `fields` takes endpoints from a block of any mode | `minimal` −7.53 % / −0.27 dB; from the same mode only −4.64 % / −0.18 | yes |
| `coarse` clears the p-bits of modes 0 to 3, which store no alpha | 0.7 points for the same PSNR | yes |
| `slight` reuses blocks within 4.5 levels instead of 3 | −11.75 % / −1.11 dB instead of −9.83 % / −0.97 | yes |
| `coarse` on one 8-bit grid for every mode | saves as much only at 3 bits, a mixed gain | no |
| `coarse` falls back to fewer bits until the bound holds | what a looser bound saves, for 0.1 dB more | no |

For `slight` the reuse bound is the lever: loosening the coarsening bound costs about three times the PSNR for each
point saved.

## Lossy conditioning

The steps are in `uot_texture_codecs::bc7::condition`. Each changes a block only within an error bound: the RMS over the
visible texels, in levels of 255, above the plain encode's own error against the source frame. In a chain (`a+b`) every
step is held to that same bound, so the bounds do not add up.

| Step | What it does |
|---|---|
| `zrdo:<λ>:<rms>` | takes a whole earlier block of the page: the left and upper ones, the clip's adjacent frames, or one with a similar mean. Prices it as Zstd would: 7 bits a literal byte, 12 bits plus log2 of the offset for a new match, 2 bits to continue one |
| `fields:<λ>:<rms>` | takes the endpoint record of an earlier block (indices picked again) or its index record (endpoints fitted again), so one of the two repeats in the split stream |
| `coarse:<bits>:<rms>` | rounds the colour endpoints to multiples of `1 << bits` |
| `rdo:<λ>:<look-back>` | the library's RDO, for comparison |
| `flat`, `reuse`, `lrdo`, `lfields` | tried and not used: see [Negative results](#negative-results) |

Whole packages from the CPU encode, under the split and Zstd 17, and where the loss starts to show (stills at 1x to 4x,
read by the agent that made them, not a verdict of the user):

| Chain | Classic | Enhanced | PSNR, dB (C / E) | What can be seen |
|---|---:|---:|---:|---|
| `fields:30:3` | −9.6 % | −6.6 % | −0.61 / −0.15 | nothing at 4x |
| `zrdo:100:6` | −12.6 % | −9.7 % | −1.30 / −0.62 | nothing at 4x |
| `coarse:2:2+zrdo:30:3` | −13.9 % | −11.7 % | −0.71 / −0.64 | nothing at 4x |
| `coarse:2:4+zrdo:100:6` | −21.4 % | −17.7 % | −1.98 / −1.63 | a faint 4×4 grid on wing membranes at 4x |
| **`coarse:3:8+zrdo:100:8`** | −29.5 % | −23.6 % | −3.76 / −3.05 | **the first step that shows on a close look** (2x and 4x) |
| `coarse:4:8+zrdo:100:12` | −35.2 % | −25.6 % | −5.09 / −3.41 | block patches at 1x on the large bodies |
| `coarse:4:16+zrdo:300:16` | −46.8 % | −34.2 % | −8.11 / −6.24 | obvious at normal zoom |

- **`zrdo` gets the library RDO's saving for a tenth of its error.** The bound decides how many blocks change; λ above
  30 changes nothing.
- **`coarse` is the cheapest step per dB,** but SSIMULACRA2 sees it most: 2.5 to 2.8 points at `coarse:2:2`, since flat
  gradients step.
- **Package averages hide the large bodies.** `zrdo:100:6` loses 3.8 to 7.1 points of SSIMULACRA2 on bodies above 192
  px, more than `coarse:2:2+zrdo:30:3` (3.3 to 4.3), though its package figure is better.
- **Conditioned pages decode as fast as plain ones,** except `zrdo:100:6` on Enhanced under fields and LZ4 HC, 22 %
  slower in one run.

How it was measured, for a comparison later: PSNR over the visible texels against the source frames, not the plain
encode; SSIMULACRA2 on every 50th placement over grey 128; flicker as the RMS change between consecutive frames of a
clip where the source does not change.

## Negative results

Lossless, against plain Zstd 9 (Classic / Enhanced):

| Tried | Result | Why |
|---|---|---|
| Higher levels alone | 19: −3.61 / −2.82 %; 22: −4.02 / −3.09 % | 15 to 25 times the encode for level 19 |
| Long-distance matching | +0.78 / +0.52 % | level 9's window already covers a page |
| 2 or 4 pages a frame | −0.67 / −0.57 %, −0.99 / −0.95 % | pages share little, and a clip would decode them all |
| Frames of 256 to 16 KiB | +7 to +36 % | nothing reads less than a page |
| Dictionaries | at most 1.3 %; on top of the split 0.24 points | a page has its own history; LZ4 offsets reach 64 KiB only |
| Byte shuffles | +1 to +50 % | BC7 fields cross byte boundaries, and the shuffle breaks the 16-byte repeats |
| Transposed field records | +11.19 / +7.37 % | the same |
| Exact block reuse | not built | 18 % (Classic) and 6 % (Enhanced) of the visible blocks repeat in their page, which Zstd already codes as matches |
| The 20 % LZ4 HC rule | +9.36 / +9.99 % | the median page gets faster, p95 and p99 do not |
| xz | 11 to 16 % smaller with the split | 15 to 21 times slower to decode |
| A codec per body size | points between the uniform choices | no class has a trade-off of its own |
| Endpoint prediction (XUBC7 style) | 6.5 to 10 points worse than the split | a residual is as wide as the value, and the exact repeats are lost |
| XOR of the indices too | 11 to 12 points worse again | |

- **A trap with Zstd dictionaries:** Zstd sizes its tables for the dictionary, so a whole page came out 3 to 18 %
  larger. Pinning the level's parameters fixes it in the tool:
  `--zstd=wlog=22,clog=21,hlog=22,slog=6,mml=5,tlen=16,strat=5`.
- **An open lead:** `pred-none-bytes`, the split with each endpoint value in a byte of its own and no prediction, is 0
  to 1 point smaller with Zstd (−9.26 against −8.81 % and −8.73 against −8.04 % at level 19, on a sample) and 2.2 to 2.4
  points larger with LZ4 HC. Clips could still be joined alone. Not measured on whole packages.

Lossy:

- **The library RDO moves silhouettes:** 2,000 to 25,000 more texels change coverage on 21 Classic pages, 209,000 to
  383,000 on 39 Enhanced ones. λ 1 with look-back 64 saves 5.08 / 5.14 % of the package for 2.0 / 1.0 dB (sample). A
  longer look-back pays more than a higher λ, −7.5, −13.1 and −17.8 % at 256, 1024 and 4096 blocks for 2.3, 2.6 and 2.8
  dB, but takes 13, 56 and 137 s a page.
- **An RDO priced for LZ4** (`lrdo`, `lfields`) is within a fraction of a point of the Zstd-priced one under LZ4 HC and
  worse under the split. The bound sets the trade, not the coder's model.
- **Reusing blocks between a clip's frames** (`reuse`) needs every frame's anchor on a block corner. That layout costs
  7.4 % more Classic pages (2.3 % Enhanced), and `reuse:2` then saves 2.2 / 2.5 % under the split for about 0.05 dB.
  Only idle clips gain: 18.4 / 12.4 % of a standing clip's blocks can stay, 2.5 / 2.2 % of a walking one's.
- **Flat blocks** (`flat:4`): −3.1 / −2.6 %; few blocks are that even.

## The tool

```sh
cargo build --release -p udd-devtools-cli --features dev-tool-tests,bc7-supercompress --bin udd-bc7-supercompress
B=<target dir>/release/udd-bc7-supercompress

$B audit mobile_anim_cc.uddp cc                 # entries, codecs, sizes
$B blocks mobile_anim_cc.uddp cc --every 4      # modes, repeats, transparent blocks
$B sizes mobile_anim_cc.uddp cc --every 8 --methods stored,none+zstd:9,fields+zstd:17,none+rule:9:12:20
$B timing mobile_anim_cc.uddp cc --methods stored,fields+lz4hc:12 --reps 5 --parallel-passes 3
$B classes mobile_anim_cc.uddp cc --bounds 96,192,384
$B bodies mobile_anim_cc.uddp cc --bounds 96,192,384 --bodies 400,12,9 --methods none+zstd:9,fields+zstd:19 --reps 5
$B crowd mobile_anim_cc.uddp cc --layout stored --bounds 96,192,384 --mix random,people --lru 0,2,4,6,8,16 \
    --config today=none+zstd:9 --config split=fields+zstd:19@clip
```

- **A method** is `stored` or `<transform>+<backend>`. Transforms: `none`, `split<E>[t<N>]` (byte planes), `modesort`,
  `fields`, `fields-shuf`, `pred-<none|prev|up|med>-<packed|bytes|planes>[-xi]`. Backends: `zstd:L[:long]`, `xz:P[e]`,
  `lz4hc:L`, `rule:Z:L:P`, and for `zstd` and `lz4hc` the forms `-chunks:L:KiB`, `-dict:L` and `-dict-chunks:L:KiB`.
- `sizes` also takes `--group N` (pages a frame) and `--dict-kib` (trained on the even pages, measured on the odd).
- `crowd` takes `--crowds` (20), `--mobiles` (34), `--seed`, `--reps` and `--pages` (pages stored by `lossy --store`).
  `@clip` joins per clip. With `--layout classes` a configuration names one method per body size, separated by `/`.

`lossy` reads a BC7 package and the same pack with `--raw`, whose pages have the same layout and hold the source pixels:

```sh
udd-cli pack pack-mobile-anims --ccdir "<Classic>" --output cc_bc7.uddp --bc-encode-device cpu
udd-cli pack pack-mobile-anims --ccdir "<Classic>" --output cc_rgba.uddp --bc-encode-device cpu --raw --zstd=3
$B lossy cc_rgba.uddp cc_bc7.uddp cc --every 60 --check --ssim-every 50 --methods fields+zstd:17 \
    --variants fields:30:3,coarse:2:2+zrdo:30:4.5
$B lossy cc_rgba.uddp cc_bc7.uddp cc --methods fields+zstd:17 --variants fields:30:3 --store store/cc
$B condition cc_bc7.uddp cc store/cc/fields_30_3 mobile_anim_cc.uddp    # a package with those pages, the rest copied
```

`condition` also copies `metadata/strides.bin` and `stride_sources.bin`, whose hashes are of the unconditioned frames;
the packer hashes the conditioned ones. So only those two payloads differ from a pack at the same level.

- `--plain stored` takes the package's own blocks as the plain encode (needed for a GPU pack), `--plain cpu` encodes
  them again.
- `--clip <body>:<action|walk|stand>:<direction>` with `--clip-dir` writes side-by-side videos of the source, the plain
  encode and the variants; `--ladder-dir` writes the held and toggled versions.
- `--layout aligned` replays the packer with every anchor on a block corner, for `reuse`.
