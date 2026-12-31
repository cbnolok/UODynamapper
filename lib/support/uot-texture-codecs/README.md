# uot-texture-codecs

`uot-texture-codecs` provides GPU texture codec support for the UODynamapper
conversion pipeline. It is feature-gated so that callers only compile what they
need.

## Features

### `bc7-encode` (default: off)

SIMD-assisted BC7 analytical encoder and decoder, translated and incrementally
optimized from the basis-universal implementation.

- Full BC7 mode support with analytical block encoding.
- `encode_to_bc7_keeping_clear_texels` for pictures drawn with an alpha test: every
  texel with alpha 0 decodes to alpha 0 exactly, which the plain encoder does not promise.
- SIMD acceleration via the `wide` crate (SSE2 / AVX2 / NEON-compatible).
- Parallel encoding via `rayon`.
- **BC7 RDO pass** (Rate-Distortion Optimization): deliberately allows tiny,
  bounded visual changes to make neighboring BC7 blocks more compressible by the
  outer package compressor (zstd). This keeps textures GPU-ready while improving
  disk size and streaming locality at no extra VRAM cost. It is an opt-in: the
  packers default to lambda 0 (`NO_BC7_RDO_LAMBDA`), since the default request
  lambda of 0.05 saves no bytes on the atlas pages measured.

The encoder is inspired by:
- [basis-universal](https://github.com/BinomialLLC/basis_universal/tree/master/transcoder)
  for the analytical BC7 codec.
- [bc7enc_rdo](https://github.com/richgel999/bc7enc_rdo) for the RDO pass.

### `ktx2` (default: off)

KTX2 container reading/writing for single-level BC7 textures, with optional
Zstd supercompression. Used by the `pack-radar` command in `udd-cli pack` and other
paths that need GPU-ready KTX2 output.

## Notes

- When neither feature is enabled the crate is essentially a stub; it compiles
  with no optional dependencies.
- The BC7 decoder is always available (no feature gate) for reading DDS/BC7
  blocks during inspection and conversion.
- See [the RDO optimization notes](../../../docs/dev_wiki/impl_bc7/bc7_rdo_optimization_notes.md)
  for measured attempts that were reverted and their validation constraints.
