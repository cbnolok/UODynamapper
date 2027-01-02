# udd-assets

Reads the converted `.uddp` packages. Each package has one type here, which opens the file, checks its version and gives typed records and decoded pixels. `dynamapper` and the tools read packages through this crate, and `udd-conv` writes them with its record types.

The layouts are in [UDDP formats](../../docs/dev_wiki/UDDP_FORMATS.md); the last column names the section.

| Package | Type | Source | Section |
|---|---|---|---|
| `mapN`, `staticsN` | metadata records only (`map_metadata`); the renderer reads the chunks | `src/metadata/` | 1 |
| `hues` | `HuesPackage` | `src/metadata/` | 1.3 |
| `tilemeta` | `TileMetaPackage` | `src/metadata/` | 2 |
| `mobile_anim_cc`, `mobile_anim_ec` | `MobileAnimCcPackage`, `MobileAnimEcPackage` | `src/animation/` | 3 |
| `world_lights` | `WorldLightsPackage` | `src/metadata/` | 4 |
| `paperdoll_ec` | `PaperdollEcPackage` | `src/animation/` | 5 |
| `multis` | `MultisPackage` | `src/metadata/` | 6 |
| `tex_art_cc`, `tex_art_ec` | `TexArtCcPackage`, `TexArtEcPackage` | `src/textures/` | 7 |
| `tex_land_cc`, `tex_land_ec` | `TexLandCcPackage`, `TexLandEcPackage` | `src/textures/` | 7 |
| `gumps_cc`, `gumps_ec` | `GumpsPackage` | `src/gumps.rs` | 8 |
| `tex_aux_ec` | `TexAuxEcPackage` | `src/textures/` | 9 |
| `effects_ec` | `EffectsEcPackage` | `src/effects_ec.rs` | 10 |
| `kr_delta` | `KrDeltaPackage` | `src/kr_delta.rs` | 11 |

Two more parts:

- `src/overrides/` reads the KDL files that correct a package or decide in its place: `TilemetaOverrides`, `EcSurfaceOverrides`, `EcTerrainOverrides`, `PaperdollOverrides` and the terrain routes. An unknown node or property is an error with its line and column.
- `src/animation/mobile_strides.rs` holds the measured strides: how far a creature moves in one walk or run cycle. `load_mobile_anim_clips` opens either animation package, `plan_strides` says which clips to measure again, `write_package_strides` stores the result, and `format_stride_table` and `parse_stride_table` handle `MobileStrides.tsv`. The measuring itself is in `uot-gpu-compute`.

## Notes

- `AtlasCacheOptions` turns the cache of whole decoded pages on. It is off by default.
- An Enhanced package can hold a Kingdom Reborn package of the same layout. `common::open_kr_section` opens it in place.
- A package of another version does not open; the message says to repack it.
- `effects_ec` leaves some of the work to its reader, such as which systems an entry plays and the seconds of simulation before the first picture ([what and why](../../docs/dev_wiki/UDDP_FORMATS.md#105-what-the-package-leaves-to-the-reader)). [`effect-player`](../ec-effects/effect-player/README.md) does that work for Dynamapper and the inspector.
- The feature `bc7-encode` passes on the BC7 encoder of `uot-texture-codecs`. Reading needs no feature.

## Tests

`cargo test -p udd-assets` needs no game files. These tests need real packages and are ignored by default. Set the variables and run them with `-- --ignored`:

| Test | Variables |
|---|---|
| `tests/mobile_anim_ec_package_client.rs` | `UO_EC_CLIENT_DIR`, `UDD_MOBILE_ANIM_EC_UDDP` |
| `tests/mobile_pages_split.rs` | `UDD_MOBILE_ANIM_PLAIN`, `UDD_MOBILE_ANIM_SPLIT`: the same package without and with the BC7 field split |
| unit tests of the item definitions and the paperdoll overrides | `UDD_TILEMETA`, `UDD_PAPERDOLL_EC`, `UO_EC_CLIENT_DIR` |

The tests that compare a package with a fresh conversion are in `lib/udd-conv/tests/integration/`.
