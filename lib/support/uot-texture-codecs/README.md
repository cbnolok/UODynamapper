# uot-texture-codecs

Encodes and decodes the block-compressed textures of the project on the CPU. The GPU versions of the encoders are in `uot-gpu-compute`; they plug in here through `Bc7EncodeAccelerator` and `Bc7RdoAccelerator`.

| Module | What it does | Feature |
|---|---|---|
| `bc7` | Decodes BC7, whole or one rectangle; cuts rectangles out of block data; describes textures for upload | always |
| `bc7` (encoder) | Encodes BC7 on several threads, with or without RDO. `encode_to_bc7_keeping_clear_texels` is for pictures drawn with an alpha test: every texel with alpha 0 decodes to exactly 0, which plain encoding does not promise | `bc7-encode` |
| `bc1` | Encodes and decodes BC1 with straight colour and one bit of alpha | always |
| `bc1::rdo` | RDO for BC1 | `bc7-encode` |
| `premultiplied` | Multiplies colour by alpha before block compression, so that filtered edges do not darken, and back | always |
| `ktx2` | Writes and reads a KTX2 file with one BC7 level and Zstd, for `pack-radar --format bc7ktx2` | `ktx2` |

Both features are off by default. A crate that only reads textures needs neither.

## RDO

RDO (rate-distortion optimization) changes blocks a little so that Zstd packs them better. The texture stays a normal BC7 texture and takes the same video memory. The change is a loss, so it is off by default (`NO_BC7_RDO_LAMBDA`). A higher strength (lambda) changes more. `DEFAULT_BC7_RDO_LAMBDA`, what a request without a strength gets, is too weak to make a package smaller. Start at 1 and look at the result.

[The RDO optimization notes](../../../docs/agent_notes/bc7_rdo_optimization_notes.md) list the speed-ups that did not work, and how to test a new one.

## Tests and benchmark

```sh
cargo test -p uot-texture-codecs --features bc7-encode
cargo bench -p uot-texture-codecs --features bc7-encode --bench bc7_encode
```

## Sources

The BC7 encoder is translated from [basis_universal](https://github.com/BinomialLLC/basis_universal/tree/master/transcoder), and the RDO follows [bc7enc_rdo](https://github.com/richgel999/bc7enc_rdo).
