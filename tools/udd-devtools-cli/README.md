# Converted-asset diagnostics

Development tools that compare converted packages and measure codecs, gumps and animations. They are not in the release
archives. Keep generated packages, captures and tables outside the repository.

```sh
cargo run -p udd-devtools-cli --features dev-tool-tests --bin udd-devtools-cli -- --help
```

Every program needs the feature `dev-tool-tests`; some need a second one.

| Program or command | Extra feature | Purpose |
| --- | --- | --- |
| `package-compare`, `gumps`, `paperdoll-compare` | - | [Compare packages](#compare-packages) |
| `video-pace` | - | [Walking speed in a recording](#walking-speed-in-a-recording) |
| `mobile-frames` | `mobile-frames` | [Animation frames as PNG](#mobile-reconstruction-source-frames) |
| `mobile-flow` | `mobile-flow` | Motion between those frames; needs a GPU |
| `udd-gpu-cost` | `gpu-bench` | [Shader and upload costs](#gpu-experiments) |
| `udd-bc7-supercompress` | `bc7-supercompress` | [Compression of animation pages](#animation-page-compression) |
| `udd-webmap-codecs` | `web-codecs` | [WebP and AVIF](#web-map-codec-experiments) |
| `--example paperdoll_bc7 -- PACKAGES OUTPUT` | `bc7-supercompress` | Paperdoll pictures as BC7 with a mask of the hueable greys: sizes and quality ([results](../../docs/agent_notes/uddp_anim_format_requirements.md#gumps)) |

## Compare packages

| Command | Purpose |
| --- | --- |
| `package-compare REFERENCE CANDIDATE --repetitions 3` | Compare decoded records, keys and types; report texture storage and best in-memory read times |
| `gumps same-pixels REFERENCE CANDIDATE` | Compare whole canvases, dimensions, scale and shared-gump tables |
| `gumps score REFERENCE CANDIDATE OUTPUT.csv [--linear]` | SSIMULACRA2 scores for single gumps over grey, plus alpha changes |
| `gumps sizes PACKAGE` | Pixel storage per format and atlas storage |
| `paperdoll-compare CLASSIC_DUMP ENHANCED_DUMP CLASSIC_PACKAGE ENHANCED_PACKAGE` | Compare the gump paperdolls of two packages with archived reference images |

The equality commands fail when they find a difference. `package-compare` compares decompressed bytes, not image pixels;
use `gumps same-pixels` when the encodings differ. Its read times leave out the disk.

`paperdoll-compare` reads two dump folders, each with `index.tsv` and `paperdoll.bin`. They are external test data that
no current tool writes, so the command is of use only with an archived copy.

## Walking speed in a recording

```sh
cargo run --release -p udd-devtools-cli --features dev-tool-tests --bin udd-devtools-cli -- video-pace walk.mp4 --halves 1
```

For each stretch of movement, the command prints how fast the ground scrolls and how often the walker's step cycle
repeats. Use it to check that feet do not slide. It needs `ffmpeg`, and the walker in the centre of the view. A recording
with views side by side takes `--halves N` (default 2) and `--half I`, counted from the left. `--shifts FILE` writes the
scroll of every pair of frames.

## Mobile reconstruction source frames

```sh
cargo run -p udd-devtools-cli --features dev-tool-tests,mobile-frames --bin udd-devtools-cli -- \
  mobile-frames cc /path/to/mobile_anim_cc.uddp --body 200 --action 0 --output /tmp/horse-trot
```

The command exports the five stored facings (world directions 3-7) of one body and action as PNG, at the original size
with straight alpha. Use `ec` for Enhanced packages; `--disable-flying` then selects the action used without flying. The
exact action must exist.

`manifest.json` is written last, once every PNG is in the new output folder. Each direction keeps its source timing and
every original slot, including skipped and missing ones. A present slot links its PNG and its index in the playback
sequence. Coordinates use the crop's upper left corner and positive Y down. `anchor_px` is the frame anchor, `offset_px`
the displayed layer translation from the cell centre. Subtract the latter from the former to get the ground origin in crop
coordinates.

`mobile-flow MANIFEST --output DIR` reads that manifest and writes the motion between neighbouring frames, estimated by
the RIFE network on the GPU. `--direction N` limits it to one facing, `--cyclic` adds the pair from the last frame to the
first.

## GPU experiments

```sh
cargo run --release -p udd-devtools-cli --features dev-tool-tests,gpu-bench --bin udd-gpu-cost -- --help
```

| Command | Purpose |
| --- | --- |
| `real` | Compile the current item shader and labelled variants of its text. `--assets PATH`, before the command, names another assets folder |
| `run DUMP_DIR cc` or `ec` | Measure sampling, hue lookup and branching on synthetic layouts |
| `compile DUMP_DIR cc` or `ec` | Measure their compilation |
| `upload DUMP_DIR cc` or `ec` | Measure uploads |

The dumps (`cc.gpu`, `ec.gpu`) come from the `qd` experiment in
[`lossy.rs`](../../lib/udd-conv/tests/integration/mobile_anim_codec/shrink/tiny/lossy.rs), which writes them to the folder
named by `MOBILE_ANIM_CODEC_DUMP_DIR`. Timings hold for the GPU they were taken on.

`real` does not draw. It refuses a variant whose text the shader no longer has. After editing the bindings or imports of
the item shader, check all variants without a GPU:

```sh
cargo test -p udd-devtools-cli --features dev-tool-tests,gpu-bench --bin udd-gpu-cost
```

## Animation page compression

```sh
cargo run --release -p udd-devtools-cli --features dev-tool-tests,bc7-supercompress --bin udd-bc7-supercompress -- \
  sizes mobile_anim_cc.uddp cc --methods stored,none+zstd:9,fields+zstd:17
```

The program measures how the BC7 pages of an animation package would store and decode under other methods. A method is
`stored`, or a transform and a coder such as `fields-shuf+zstd:19`.

| Command | Purpose |
| --- | --- |
| `audit`, `blocks` | What the package holds: entries, page use, block kinds |
| `sizes`, `timing` | Size and decoding time under each method |
| `classes`, `bodies`, `crowd` | The effect of page layout: by body size, by body, and for crowds appearing in the game |
| `lossy` | Size and quality of lossy variants, measured against a lossless package |
| `condition` | Writes a copy of a package with the pages of one lossy variant, to look at in the game |

The results behind the packers' defaults are in
[BC7 animation page compression](../../docs/agent_notes/bc7_anim_supercompression.md).

## Web-map codec experiments

```sh
cargo run --release -p udd-devtools-cli --features dev-tool-tests,web-codecs --bin udd-webmap-codecs -- \
  --output /tmp/webmap-codecs --skip-avif /path/to/crop.png
```

Inputs are 512x512 PNG crops with distinct file names. The tool compares WebP and AVIF in size, time, SSIMULACRA2 score and
colour error. AVIF needs `avifenc` and `avifdec`; `--skip-avif` leaves it out. `--water-crop NAME` adds a check of the red
channel for a crop of water. The web map itself is made with [webmap-export-cli](../webmap-export-cli/README.md).

Tools for seams and overlaps in the renderer are in the [renderer helpers](../../scripts/dev-helpers/renderer/README.md).
