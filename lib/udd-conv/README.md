# udd-conv

`udd-conv` builds Dynamapper's `.uddp` packages from the client files. `udd-conv-cli` and `udd-conv-gui` are front ends of
this crate; a packer added here needs an entry in each.

For the commands, see the [`udd-cli` reference](../../tools/udd-conv-cli/README.md). For the order of a full build and the
use of each package, see the [asset pipeline](../../docs/dev_wiki/ASSET_PIPELINE.md). The byte formats are in
[UDDP formats](../../docs/dev_wiki/UDDP_FORMATS.md).

## Packages and their modules

| Package | Module |
| --- | --- |
| `tex_art_cc`, `tex_land_cc` | `textures::tex_art_cc`, `textures::tex_land_cc` |
| `tex_art_ec` | `textures::tex_art_ec`; `textures::kr_items` (Kingdom Reborn section), `textures::effect_stand_ins` (pictures for items the client draws only as effects) |
| `tex_land_ec` | `textures::tex_land_ec`; `textures::tex_land_kr` (Kingdom Reborn section) |
| `tex_aux_ec` | `textures::tex_aux_ec` |
| `tilemeta` | `metadata::tilemeta`, `metadata::tilemeta_overrides` |
| `hues`, `multis`, `world_lights` | `metadata::hues`, `metadata::multis`, `metadata::world_lights` |
| `mapN`, `staticsN`, radar images | `maps::cc_map`, `maps::cc_statics`, `maps::cc_radar` |
| `gumps_cc`, `gumps_ec` | `gumps::cc_gumps`, `gumps::ec_gumps` |
| `mobile_anim_cc`, `mobile_anim_ec` | `animation::mobile_anim_cc`, `animation::mobile_anim_ec` |
| `paperdoll_ec` | `animation::paperdoll_ec`, `animation::paperdoll_ec_dress` (which garments a robe covers) |
| `effects_ec` | `effects_ec` |
| `kr_delta` | `kr_delta`; `kr_sections` adds the Kingdom Reborn sections to the packages |

## Shared modules

| Module | Task |
| --- | --- |
| `atlas` | Block compression on CPU and GPU, page compression, pixel bounds |
| `upscaling` | Filter chains and upscale profiles |
| `animation::mobile_strides`, `animation::stride_cache`, `animation::stride_sources` | Measuring walk and run strides, and keeping them across repacks |
| `animation::mobile_prescale` | Double-size frames made while packing |
| `maps::classic_sources`, `maps::classic_patches` | Choosing MUL or UOP sources; `verdata.mul` and the dif files |
| `conversion_tables` | Finding the KDL tables shipped with the tools, or a folder of replacements |
| `source_paths` | Finding client files |

The category modules own the files. The crate root also exports most of them under their short names:
`udd_conv::tex_land_ec` and `udd_conv::textures::tex_land_ec` are the same module.

## Conventions

- Progress is reported as `tracing` spans, which the command line draws with `tracing-indicatif`. Messages go through `log`;
  the target `udd_conv::verbose_packaging` holds the detailed ones.
- A packer never writes into a client folder by itself; the caller gives the output path.
- How Enhanced terrain materials are routed is described in
  [Land textures and transitions](../../docs/dev_wiki/rendering/LAND_TEXTURES_AND_TRANSITIONS.md).
- `tests/integration` holds the package tests. Those that read real client files need an environment variable with the
  client folder, named in the test file.
