# Enhanced frame speckle

Where the darker specks on bright parts of the Enhanced creature animations come from, and what we do about them. The
specks are in the client's own frames. Since 2026-11-23 the packers remove the worst of them with a median that touches
only clipped highlights, before anything else is made from a frame. The bench crate is
[`ec_frame_quantization/`](ec_frame_quantization/).

## What ships

- **The filter** is in `lib/udd-conv/src/animation/frame_filters.rs` (`none`, `highlight`, `median`). A texel becomes
  its 3x3 neighbours' channel median when it stands out from them: distance 12, and 2.5 times the neighbours' own
  spread. `highlight` does so only where at least 3 of the 9 window texels have a channel at 250 or above.
- It changes only the RGB of solid texels whose 8 neighbours are solid and of the same hue class. Alpha, the antialiased
  edge and the hue mask stay as decoded. In a clipped area red stays at 250–254, so the hue key (the red byte) barely
  moves.
- **Defaults:** `highlight` for Enhanced, `none` for Classic. The per-body choices, made by eye, are in
  [`MobileFrameFilters.kdl`](../../dynamapper/assets/cc_ec_convtables/MobileFrameFilters.kdl).
- **`median` on three bodies only:** the dragon (12, drawn from frames 59) and the young rotworm 286. On the dragon the
  highlight filter leaves orange spots on the tail, and its skin has no fine texture to lose. On the other reviewed
  bodies the full median flattens scales, feathers, rings or the efreet's carpet.
- **It runs at pack time** because it has to come before the atlas, SPAN and RIFE, and because it then costs nothing at
  run time. Packing takes 0.21 s a megapixel on one thread, about 30 s on 20 threads for the Enhanced set's 1.5 G solid
  texels.
- **A filter change keeps the measured strides.** A stride is looked up by its clip's frames, which a filter changes, so
  packages record the client frames each clip was made from (`metadata/stride_sources.bin`) and a repack carries the
  strides over.

## Why: the specks are clipped highlights and rendered texture

- **Our pipeline does not add them.** The package's frames measured the same as the source frames; SPAN 2x and RIFE
  carry the specks over.
- **They are not palette quantization.** An `AnimationFrame` entry has one 256-colour palette for all frames of an
  action. A speck lies about 4 palette steps from its neighbours (median 4.2; KR 4.6), and about 30 palette colours lie
  nearer to them than the speck does. A quantizer would have picked one of those.
- **They are not dithering.** Dither-like windows are 12–16 times rarer than in a re-quantized control (2–4 times in
  KR).
- **On the dragon (59) they are clipped highlights.** 35 % of its interior texels have red at 250 or above, against 4.7
  % in the KR client's render of the same model, and 54 % of its outliers are in clipped areas. There red is 254
  throughout while green runs 147–215 and blue 107–164, so the skin's brightness steps show as hue steps, pale yellow
  beside orange. KR shows the same blotches, softly: 21 outliers per 1000 interior texels against 57.
- **Elsewhere they are mostly texture:** the scales of 197 and 198, the stone of 829, the shell of 1288.

Survey over every action of every body. An outlier is an interior texel at least 20 (RGB distance) from its 8
neighbours' channel median and at least 3 times the neighbours' own median distance to it.

| | Enhanced | KR |
|---|---:|---:|
| Bodies with frames | 868 | 538 |
| Outliers per 1000 interior texels, median body | 27.2 | 37.2 |
| Outliers per 1000, texel-weighted | 36.8 | 35.6 |
| Interior texels with a clipped channel (250 or above) | 7.4 % | 6.3 % |
| Outliers per 1000 in clipped areas / elsewhere | 67.1 / 34.4 | 63.3 / 33.7 |
| Bodies with more than 10 % / 25 % clipped | 212 / 70 | 131 / 40 |

The most clipped large Enhanced bodies are 286 (63 %), 1411 (44 %), 256 (35 %), 59 (35 %), 180 (31 %) and 797 (29 %).
Enhanced clips more than KR in only 135 of the 502 bodies both have, so these are single overexposed models, not a trait
of the client.

## What was tried

Outliers per 1000 interior texels on the dragon's back, 49.2 in the source. "Edge" is the Sobel energy on the strongest
tenth of edges, 1.0 when they are kept.

| Option | Outliers | Edge | Result |
|---|---:|---:|---|
| **Median on clipped highlights only** | **33.0** | **0.999** | Shipped. Changes 4–8 % of the dragon's texels, 0–1 % on mostly unclipped bodies, none on 794 and 1288. Softens 286 a little (edge 0.981) |
| Median everywhere | 17.8 | 0.984 | Flattens scales and stone (198: PSNR 20.2). Used per body only |
| Palette-aware de-quantization | 58.4 | 0.998 | Specks stay: they are 4 palette steps out, not 1 |
| Bilateral | 50.3 | 0.997 | Specks stay |
| Guided filter | 39.9 | 0.953 | Blurs the edges; specks only fade |
| Dark-speck filter for smooth areas | | | Misses the dragon's specks: the bright field around them is not smooth |
| SPAN weights 4xNomosUni_span_multijpg | | | Sharper, and keeps the specks: 8.9 ‰ at 2x against 4.7 with mssim |
| 1x-DitherDeleterV3-Smooth (WTFPL) | | | About 17 M MACs a pixel, 40 times SPAN: about 600 ms for one 215x167 frame |
| 1x-Spongebob-De-Quantize | | | Licence CC-BY-NC-4.0 |
| 1x-DeNoise-realplksr-otf (CC-BY-4.0) | | | Needs a RealPLKSR port |

What follows a filtered frame:

- The RIFE in-betweens inherit its speck density almost exactly (dragon 65.8 → 34.5 ‰) and add no flicker.
- BC7 gains 0.0–0.6 dB, and the compressed size moves by under 1.5 %.

## Reproduction

The crate builds outside the workspace, with its own target. `survey` takes about 3 minutes per client on 20 threads;
`frames`, `clip` and `measure` use the GPU.

    cd docs/agent_notes/ec_frame_quantization
    CARGO_TARGET_DIR=<scratch>/target cargo build --release
    B=<scratch>/target/release/ec-frame-quantization-bench
    EC="<Enhanced client folder>"; KR="<KR client folder>"
    $B survey "$EC" 0 survey_ec.tsv          # and "$KR"
    $B palette "$EC" 59 22                   # palette, outlier distances, dither controls
    $B pair "$EC" "$KR" 59 22
    $B source-body <package dir> 12
    $B frames "$EC" <package dir> bodies dragon59=59:22:1:2 dragon59tail=59:0:4:2 b198=198:0:1:3 ...
    $B clip "$EC" clip source,highlight,median dragon_walk=59:22:1 dragon_fly=59:0:4
    $B measure "$EC" 59,197,286,123,829,1288 1 4 measure.tsv
    $B timing "$EC" 59,198,829 1
    python3 -I -B sheets.py sheet bodies visuals dragon59 75,5,110,70 source,package,highlight,median
    python3 -I -B sheets.py flicker bodies visuals dragon59 75,5,110,70 highlight,median
    python3 -I -B sheets.py motion clip visuals dragon_walk 10 highlight,median
    python3 -I -B fold_span.py 4xNomosUni_span_multijpg.safetensors span_4x_nomos_f16.safetensors

`sheets.py` lays out the bench's crops as sheets, flicker clips and motion clips. `fold_span.py` folds a SPAN checkpoint
into our tensor layout; it reproduces the shipped mssim file to a relative difference of 3e-4, and showed that the
checkpoint's own `eval_conv` tensors are stale, so fold the training branches instead. To try other weights, copy the
folded file over `lib/support/uot-gpu-compute/models/span_4x_mssim_f16.safetensors` and build into a separate target.

Models: [4xNomosUni_span_multijpg and the shipped
4xmssim_span_pretrain](https://openmodeldb.info/models/4x-NomosUni-span-multijpg),
[2xNomosUni_span_multijpg_ldl](https://huggingface.co/Phips/2xNomosUni_span_multijpg_ldl),
[1x-DitherDeleterV3-Smooth](https://openmodeldb.info/models/1x-DitherDeleterV3-Smooth),
[1x-Spongebob-De-Quantize](https://openmodeldb.info/models/1x-Spongebob-De-Quantize),
[1x-DeNoise-realplksr-otf](https://openmodeldb.info/models/1x-DeNoise-realplksr-otf).
