# The analytical BC7 encoder: alpha plane, solid blocks, open bugs

What the CPU encoder in `lib/support/uot-texture-codecs/src/bc7/analytical.rs` does for alpha and for solid blocks, why,
and which of its paths still write wrong blocks. Packages built with `--bc7` before 2026-11-05 keep the old, worse
blocks until they are rebuilt from source; those built before 2026-10-25 also keep the wrong solid blocks.

## Alpha gets its own plane when it decodes closer

Modes 4 and 5 can give one channel its own weight plane. That suits a sprite's edge, where alpha falls from solid to
nothing while the colour stays put. As its last step, `pack_bc7_rgba` tries alpha's plane on every block whose alpha
varies, decodes that block and the search's best one with `decode_bc7_error_bounded`, and keeps the closer. Opaque
blocks return to `pack_bc7_rgb` first and solid blocks take the solid path, so neither changes.

The search alone is not enough, for two reasons:

- `detect_dp_channel` offers a channel its own plane only when its correlation with each other channel is under 0.35. On
  a sprite's edge the source holds transparent black, so alpha falls together with the colour and the correlation is
  high, exactly where the plane helps most.
- `pack_mode4_or_5` only estimates its error: it reports `rgb_sse + a_sse / 2` and never decodes.

An earlier bug hid all this: `encode_mode4` with index flag 0 packed each weight plane into the other's field, so a
block decoded differently from what the search had scored. `alpha_plane_is_kept_when_it_decodes_closer_on_sprite_edges`
checks the choice through the `dds` decoder, not the encoder's own.

Gains, measured 2026-11-05 with the field order already fixed, before → after the alpha plane:

| Package | Sprites | Painted RGB dB | Alpha dB | Per-sprite RGB dB: median | p5 | min |
|---|---:|---:|---:|---:|---:|---:|
| `tex_art_cc --bc7` | 39196 | 28.02 → 33.04 | 31.08 → 57.22 | 29.01 → 35.61 | 20.34 → 25.96 | 13.12 → 13.62 |
| `tex_art_ec --art-bc7` | 12524 | 38.46 → 45.56 | 38.05 → 49.64 | 35.73 → 49.46 | 25.34 → 35.46 | 15.18 → 22.26 |

| Animation set, SSIMULACRA2 on body mosaics | Median | Bodies at 80 or better | zstd 19 disk |
|---|---:|---:|---:|
| Enhanced | 69.99 → 85.40 | 163 → 712 of 926 | −0.7 % |
| Classic | 68.37 → 87.51 | 193 → 782 of 1022 | +2.6 % |

It costs 0.14 worker seconds a megapixel on animation frames, against 0.05 without it.

Limits that remain:

- The comparison has no weight for what shows. BC3 keeps Enhanced edges closer: 0.211 levels of error against 0.628.
- Intel's ISPC encoder (Basic) keeps the worst bodies better. SSIMULACRA2 median / p5 / min on a named sample,
  2026-11-05: Enhanced 86.12 / 65.25 / 65.08 here against 86.94 / 74.10 / 70.34, Classic 86.31 / 61.22 / 54.52 against
  86.46 / 68.65 / 62.95. On partial blocks what is left is the colour, not the alpha.
- Storing colour under transparent pixels (the "colour step") is not done: the user dropped it on 2026-11-05
  ([requirements](uddp_anim_format_requirements.md#8-decisions)).

## Solid blocks need endpoints made for selector 1

A block of one colour takes mode 5 with colour selector 1 for every texel. The selector is shared by the three RGB
channels and fixed by the block's tail, so the endpoint table must be solved for the weights 43/64 and 21/64 after the
7-bit endpoints are expanded by bit replication. Pairs that are optimal for another selector cannot be reused.

An earlier table did reuse them and was wrong for 246 of 256 channel values: constant blocks became dark patches with
alpha still 255, most visibly on the Enhanced reflection image 1000017. Pillow agreed with our decoder, so the stored
blocks were wrong, not the decoder. The table is now generated at compile time, and
`solid_mode5_roundtrips_every_channel_value_exactly` covers every value.

Do not compensate for old packages in a shader or in the decoder: different source colours can share one wrong pair.
Specification: [Microsoft BC7 format](https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc7-format).

## Open: the subset modes write wrong blocks ("bugs B")

Only `FLAG_USE_2SUBSETS` and `FLAG_USE_3SUBSETS` reach these paths. The packers set neither, but `benches/bc7_encode.rs`
does, so its comparisons of the subset modes read wrong blocks.

- `encode_mode1` and `encode_mode2` swap the endpoints of every subset (mode 1 the p-bits too) when only the first
  subset's anchor is inverted.
- `pack_bc7_rgb`'s three-subset search offers mode 0 partitions up to 63, but mode 0 stores the partition in 4 bits.
  Every block tried with a partition of 16 or more decoded wrong.

Fix these before using the flags. The gain would be small for its price: mode 7 alone adds 2–3 dB on opaque blocks at
26–37 times the encode time.
