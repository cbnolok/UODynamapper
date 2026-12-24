# EC sprite source geometry

Where the size, crop and position of an Enhanced sprite come from, and what is drawn when the Enhanced package lacks
one. The size of a source pixel and its window are authored per item in `tileart.uop`; the packages carry them, and
drawing, picking and the inspector read the same record.

## Asset names are authoritative

A record is identified by its entry name (`build/tileart/%08d.bin`, `tileart_entry_hash`), not by the ID stored in it:
nine stored IDs repeat, and 22 named static assets store another ID. Reading by stored ID lost real statics and let
large creature records overwrite them after truncation to 16 bits. `ArtDefinition::from_package` loads the 16-bit
namespace by hash; `source_tile_id` keeps the original 32-bit field.

## Scale and window

From `UOSA.exe` 4.0.102.3 at `0x4592e0` and `0x459b00`
([ordinary sprite findings](ec_original_water_code.md#ordinary-sprite-windows-and-legacy-artwork)):

- A source pixel measures `0.021427423 * descriptor_scale` on both camera-plane axes. The default legacy scale is 1.5,
  so in legacy pixels the size is `descriptor_scale / 1.5`: 2/3 for a default world-art sprite. Scales differ per item,
  so no single global ratio is right (the former 44/64 was 3.125 % too large).
- World-art windows include their end pixel: add one to both end coordinates. Legacy windows exclude it. Degenerate
  windows, material surfaces and the bit-34 camera quad are handled apart and are not covered by this finding.
- `metadata/sprite_geometry.json` in `tex_art_ec.uddp` is required: per slot, the owner's original descriptor, the source
  family chosen and the texture ID. The reader rejects a missing file or a bad scale; it never guesses one. Slots that
  share an image can still have different scales.
- The packer trims alpha after the window. `ec_start_x`, `ec_start_y` in the tilemeta are the trimmed image's place in
  its source, not billboard offsets, and the slot's draw offsets already hold the trim: do not apply it again
  ([art trimming](../dev_wiki/rendering/tex_art_ec_trimming.md)). Art and tilemeta must come from the same build.
- Places to check on map 0: the plant 3240 (scale 0.8) at `(1046,2253)`, and the legacy cranes at `(500,768)` and
  `(4569,2308)`, whose parts come apart when the source pixel's size is wrong.

## Measured alignment against Classic art (2026-11-15)

In Classic pixels from a tile's south vertex, the clients place world art with its left edge at
`-22 + x_off * s / 1.5` and its bottom at `y_off * s / 1.5` (UOSA `0x00459b00`, `0x004598d0`; KR `0x00442430`,
`0x004422b0`). `resolve_static_billboard_bounds` with the Enhanced anchor `(0.5, 1.5)` gives this; the test is
`enhanced_sprites_stand_where_the_clients_place_world_art`. KR's records have the same windows and offsets as EC's for
12,800 of 12,802 items.

Each silhouette was cross-correlated with the Classic one. For 7015 scale-1 items the best shift has median (0, 0) and
mean (-0.1, +0.4) pixels, and 64 % lie within one pixel, in every category. So placement does not explain misaligned
ordinary items. The 193 items with another scale (nearly all clothes, weapons and statuettes) would fit better shifted
by about `33 * (1 - s) / 1.5` pixels right and up; the clients scale about the base point and the renderer follows them.

## KR-only artwork and runtime fallback

`tex_art_ec.uddp` holds WorldArt; legacy-sourced slots are left out on purpose. With EC art selected, a static is drawn
from the first of these that is present (`render/statics/static_source.rs`):

1. its WorldArt slot;
2. the Classic slot `graphic + 0x4000`;
3. the Classic slot of its tiledata texture alias;
4. the client's `missing.tga`.

- The source is chosen before wetness, depth class, scale and picking, and all of them use that source: a Classic
  fallback keeps Classic pixel size, anchor, flat-art rule, wet flag, hue and translucency.
- Atlas pages are keyed by source as well as page number (`ArtPageKey`): equal numbers in two packages are different
  pages. Classic art IDs are u32, because `graphic + 0x4000` overflows u16 above 49,151.
- BC7 pages stay compressed on the GPU; an atlas of mixed formats is RGBA.
- `UseNewArt` is in the record's **flags2**. The client draws WorldArt for the 795 records with it, none in its second
  mode, and legacy art for the other 36961. The renderer does not gate the user's EC art choice on it, so EC screenshots
  with legacy art cannot prove pixel parity for WorldArt.
- The inspector names the route drawn: `cc art <slot>` for a Classic fallback, `missing art` for the last resort.
- A missing-image rectangle can be a gap in the Classic package rather than a renderer fault: check the original UOP
  first. Fixture: book 39297 at `(6403,2599,5)` on map 0, which draws from Classic slot 55681.

## Tools

All are examples of `udd-conv-cli` (`cargo run -p udd-conv-cli --example <name> -- --help`) and refuse to overwrite.

| Example | What it does |
|---|---|
| `inspect_ec_sprite_geometry` | Original descriptors against packed slots; `--verify-pixels ID` with `--tilemeta` compares pixels |
| `rebuild_ec_sprite_assets` | Rebuilds matching `tex_art_ec.uddp` and `tilemeta.uddp` without the terrain |
| `inspect_ec_sprite_hue_crops` | Which sprites have a usable hue mask, and its crop |
| `find_hued_statics` | Finds placements of an item; `--include-unhued --ec-source scaled-world` for scaled WorldArt |
| `compare_classic_art_packages` | Two `tex_art_cc.uddp`: slots lost, images and geometry changed |
| `compare_classic_sprite_source` | Exports an original and a packed sprite; `--allow-missing-packed` reports a missing slot |

To check a complete Classic rebuild (native size, lossless) against an older package:

```sh
cargo run -p udd-conv-cli --bin udd-cli -- pack pack-art \
  --ccdir /path/to/classic --output /new/tex_art_cc.uddp \
  --atlas-width 2048 --atlas-height 2048 --raw --zstd=8
cargo run -p udd-conv-cli --example compare_classic_art_packages -- \
  --before /old/tex_art_cc.uddp --after /new/tex_art_cc.uddp \
  --classic-client /path/to/classic --output /new/comparison.json
```

Without `--classic-client` every old image and geometry record must be unchanged. With it, a changed image passes when
the new slot matches the original UOP; a lost slot always fails.

Before capturing, run `control.py wait-ready`: it waits for the art queues as well as the terrain, since a capture could
otherwise start before the art was in. It checks CPU queues and is not a GPU fence.
