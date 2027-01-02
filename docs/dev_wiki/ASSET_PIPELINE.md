# Asset Pipeline

Dynamapper does not draw from the Ultima Online client files. It reads converted packages (`.uddp`), built once by the
tools of this repository. This page says which packages exist, what needs them, and how to build a full set.

- Every command and option: [`udd-cli` reference](../../tools/udd-conv-cli/README.md).
- The same work in a window: [udd-conv-gui](../../tools/udd-conv-gui/README.md).
- The bytes inside each package: [UDDP formats](UDDP_FORMATS.md).

The sources are the client folders of the Classic Client (CC) and the Enhanced Client (EC). Kingdom Reborn (KR) data is
added without that client; see [below](#kingdom-reborn-sections).

## Packages

| Package | Contents | Built by | Without it, Dynamapper... |
| --- | --- | --- | --- |
| `tilemeta.uddp` | Names, flags, heights, materials, animations and item definitions of all tiles, with a KR section | `pack-tilemeta`, or `pack-ec-textures --tilemeta-output` | does not start |
| `mapN.uddp` | Land of facet N (0 to 5) | `pack-map` | does not start without at least one |
| `tex_land_cc.uddp` | Classic ground textures | `pack-texmaps` | does not start |
| `staticsN.uddp` | Statics of facet N | `pack-statics` | shows that facet without statics |
| `tex_art_cc.uddp` | Classic land tiles and item art | `pack-art` | has no Classic art to draw or to fall back to |
| `world_lights.uddp` | Classic light shapes | `pack-lights` | draws no Classic light sprites |
| `hues.uddp` | Colour ramps for dyed items, creatures and gumps | `pack-hues` | cannot dye anything |
| `multis.uddp` | The parts of houses and boats | `pack-multis` | cannot place multis |
| `mobile_anim_cc.uddp` | Classic creatures and characters, with the client's body tables | `pack-mobile-anims` | draws creatures from the Enhanced package; with neither, the player is a cube |
| `gumps_cc.uddp` | Classic gumps and paperdoll | `pack-gumps` | reads the Classic gump files if they are in the package folder |
| `tex_art_ec.uddp` | Enhanced item art, with a KR section | `pack-ec-textures` | draws Classic art instead |
| `tex_land_ec.uddp` | Enhanced ground textures, terrain materials and land routing, with a KR section | `pack-ec-textures` | draws Classic land and Classic art: Enhanced art needs this package too |
| `tex_aux_ec.uddp` | Hue and surface masks, liquid inputs, light sprites, night maps, the "missing" picture, with a KR section | `pack-ec-tex-aux`, after `tilemeta` | draws Enhanced art and land without them |
| `mobile_anim_ec.uddp` | Enhanced creatures and characters | `pack-ec-mobile-anims` | draws them from the Classic package |
| `gumps_ec.uddp` | Enhanced gumps and gump paperdoll | `pack-ec-gumps` | shows the Classic gumps for both choices |
| `paperdoll_ec.uddp` | Frames of the Enhanced 3D paperdoll | `pack-ec-paperdoll` | shows the gump paperdoll |
| `effects_ec.uddp` | Enhanced particle effects | `pack-ec-effects` | draws no particle effects: items and spells show their animation frames |

Two more files belong to the tools. `kr_delta.uddp` is the KR data the packers start from
([its page](../../lib/uocf/assets/kr/README.md)). `pack-radar` writes an overview picture of a facet (`facet0N.dds`),
which Dynamapper does not read.

The package folder is `udd_path` in `runtime_assets.toml` (default `uddp/`). Gumps and paperdoll load only with
`load_gumps = true` in the same file. A missing optional package is logged at startup.

## Build a full set

```sh
python3 scripts/uddconv/uddconv.py all --ccdir /path/to/cc --ecdir /path/to/ec --output-dir uddp
udd-cli tool validate uddp
```

`uddconv.py` runs the packers in the right order. It is part of the source tree: it builds and runs `udd-cli` through
[`just`](../DEVELOPER_SETUP.md#convert-from-a-script). `--ecdir` is optional. `--maps 0,1` limits the facets and
`--no-animations` leaves out the largest packages. The default output folder is `target/uddp`. Format options such as
`--art-format raw --art-zstd=19` pass on to the packers; see `all --help`.

| Command | Builds |
| --- | --- |
| `all` | Everything |
| `animations` | `mobile_anim_cc`, `mobile_anim_ec` |
| `gumps`, `ec-gumps` | `gumps_cc`; `gumps_ec` |
| `maps-statics` | `mapN`, `staticsN` |

`uddconv_upscaled.py` builds the same packages with upscaled textures, except `tex_aux_ec`, `effects_ec` and
`paperdoll_ec`. It has default filters for each kind of picture; options such as `--art-upscale-pass` (Enhanced art)
replace them.

### By hand

To repack one package, run its command alone. The order matters only here:

1. `tilemeta` before `tex_aux_ec`.
2. `gumps_cc` before a `gumps_ec` that shares with it.

```sh
udd-cli pack pack-art --ccdir CC --output OUT/tex_art_cc.uddp
udd-cli pack pack-texmaps --ccdir CC --output OUT/tex_land_cc.uddp
udd-cli pack pack-ec-textures --ccdir CC --ecdir EC --art-output OUT/tex_art_ec.uddp \
  --land-output OUT/tex_land_ec.uddp --tilemeta-output OUT/tilemeta.uddp
udd-cli pack pack-ec-tex-aux --ccdir CC --ecdir EC --tilemeta OUT/tilemeta.uddp --output OUT/tex_aux_ec.uddp
udd-cli pack pack-lights --ccdir CC --output OUT/world_lights.uddp
udd-cli pack pack-hues --ccdir CC --output OUT/hues.uddp
udd-cli pack pack-multis --ccdir CC --ecdir EC --output OUT/multis.uddp
udd-cli pack pack-map-statics --ccdir CC --map-id 0 --map-output OUT/map0.uddp --statics-output OUT/statics0.uddp
udd-cli pack pack-mobile-anims --ccdir CC --output OUT/mobile_anim_cc.uddp
udd-cli pack pack-ec-mobile-anims --ecdir EC --output OUT/mobile_anim_ec.uddp
udd-cli pack pack-gumps --ccdir CC --output OUT/gumps_cc.uddp
udd-cli pack pack-ec-gumps --ecdir EC --share-with OUT/gumps_cc.uddp --output OUT/gumps_ec.uddp
udd-cli pack pack-ec-paperdoll --ecdir EC --output OUT/paperdoll_ec.uddp
udd-cli pack pack-ec-effects --ecdir EC --output OUT/effects_ec.uddp
```

## When to repack

- **After a client update**: the packages with the changed files, or everything.
- **When a package format changed**: Dynamapper refuses the old package and asks for a repack.
- **After editing a conversion table.** The tables in `dynamapper/assets/cc_ec_convtables/` are read by the packers, not
  by Dynamapper:

| Table | What it changes | Repack |
| --- | --- | --- |
| `TerrainTranscode.kdl` | Which Enhanced material replaces a Classic land id | `tex_land_ec` |
| `EcTerrainOverrides.kdl` | Textures of single terrain materials (no entries at present) | `tex_land_ec` |
| `TilemetaOverrides.kdl` | Flags and lights of single Enhanced items | `tilemeta`, or `udd-cli tool apply-tilemeta-overrides` |
| `EcMobileAnimations.kdl` | Names, kinds and wear layers of Enhanced bodies and equipment | `mobile_anim_ec` |
| `EcSurfaceOverrides.kdl` | No package: only the report `audit-ec-surface-redirection` reads it | nothing |
| `MobileFrameFilters.kdl` | The clean-up filter of each body's frames | both animation packages |
| `MobileCreatureLight.kdl` | Which Enhanced creatures get their painted light evened ([below](#the-light-of-enhanced-creatures)) | `mobile_anim_ec` |
| `MobilePrescale.kdl` | Which bodies get ready-made double-size frames with `--prescale` (off by default) | both animation packages |
| `MobileStrides.tsv` | Measured strides (ground covered in one step cycle) of known clips | both, or `udd-cli tool strides` |

Keep the old animation package at the output path when you repack: its measured strides carry over.

## Choices that affect the picture

- **BC7 or lossless.** Art, Enhanced land and animations are packed as BC7: slightly lossy, with a quarter of the video
  memory. `--raw --zstd=19` keeps every pixel. Each package can have its own format
  ([all defaults](UDDP_FORMATS.md#compression)). Classic land is always lossless. Classic gumps are lossless unless you
  pack them with `--bc1`, for a smaller package.
- **Enhanced art is the KR art.** `tex_art_ec` holds the world art of `Texture.uop`. The official Enhanced Client draws
  it only for the few items flagged `UseNewArt`, and Classic-style art for the rest. Dynamapper draws it wherever a
  picture exists, then the Classic art, then the magenta "missing" picture. The client's own Classic-style copy
  (`LegacyTexture.uop`) is not packed.
- **Items shown only by an effect.** For waterfalls and similar items the Enhanced records name a blank texture.
  `pack-ec-textures` packs the painted pictures the client still ships for them, where there is one. Unlike all other
  pictures they are repaired on the way, so that the tiles of a fall join and blend into the Enhanced land: waterfalls,
  lava falls, bursts and swamp ripples, but not the bubbles (`lib/udd-conv/src/textures/stand_in_repair.rs`). A
  `tex_art_ec` packed before 2026-12-24 has the unrepaired ones; pack it again.

### The light of Enhanced creatures

The Enhanced Client's creatures have a hard light painted into their frames: one side is burnt to white, the other is
dark. `pack-ec-mobile-anims` evens it. Burnt parts get their colour back, the two sides come closer together, and bright
creatures become a little darker. Scales, fur and markings stay. The result is stored in the frames, so it shows in
every render style. People, their clothes and worn items, and the Classic frames keep the client's light.

- **To change one creature**, edit [`MobileCreatureLight.kdl`](../../dynamapper/assets/cc_ec_convtables/MobileCreatureLight.kdl)
  and repack. `body 15 light=false` keeps the client's light on a body, `fill=false` keeps real white markings white,
  and `darken=false` keeps a white creature from turning grey. The head of the file explains each.
- **To turn it off**, pack with `--no-creature-light`, or clear **Even painted light** in the converter window. Do this
  for a comparison with the real client.
- **It costs time.** A full Enhanced pack takes 19 minutes with it and 4 without, on a laptop with 20 threads. Turn it
  off for quick trial packs.

### Gumps

The setting `gumps_and_paperdoll` in `graphics.toml` chooses the source, whatever the render style.

- `classic` shows `gumps_cc`, or the Classic client's gump files when they are in the package folder.
- `enhanced` shows `gumps_ec`, and the Classic source for ids it lacks.

`gumps_ec` can be packed in two ways. **Standalone** holds every gump. **Shared** (`--share-with`) leaves out those that
`gumps_cc` already has; it is smaller, but needs that same `gumps_cc.uddp`, or the Classic gump files, beside it.
`uddconv.py` packs shared unless you add `--no-gump-sharing`.

## Kingdom Reborn sections

`tilemeta`, `tex_art_ec`, `tex_land_ec` and `tex_aux_ec` each hold a section with the KR version of their data, in the
entry `kr/package.uddp`. Dynamapper uses the sections when the land source is Kingdom Reborn
(`land_texture_source = "kr"` in `graphics.toml`): for the land, and for the statics that continue it, such as water,
swamp and lava. Other statics keep the chosen art source.

What a contributor must know:

- **No KR client is needed.** The packers rebuild its files from `kr_delta.uddp` and your Enhanced Client. `--krdir`
  reads a KR client instead and gives the same packages.
- **Pack the four together, from the same clients.** The section of an art, land or auxiliary package is an overlay: it
  holds only what KR draws differently and takes the rest from the package around it. The statics need the sections of
  `tilemeta`, `tex_art_ec` and `tex_aux_ec` at once.
- **What counts as different.** A picture is packed when it differs from the Enhanced one by more than a threshold,
  because most KR pictures are the Enhanced ones compressed again. Terrain and material textures are compared whole
  (`KR_IMAGE_EQUIVALENCE_THRESHOLD`). Item sprites are compared through the part the item shows
  (`KR_SPRITE_EQUIVALENCE_THRESHOLD`). Both are in `lib/udd-conv/src/textures/kr_items.rs`; the packer logs every
  decision. The measures and the counts are in
  [kr_sections_in_ec_packages](../agent_notes/kr_sections_in_ec_packages.md).
- **Land.** Definitions and textures come from KR, and from the Enhanced Client where KR has none. KR has no table from
  Classic land ids to materials; its routes were measured on its maps and ship with `uocf`.
  `pack-ec-textures --kr-land-report FILE` lists the origin of each.
- **Item windows.** The Enhanced records of some items name a wrong part of their picture, which that client never
  draws. They take the part KR uses ([study](../client_research/world-art-windows/README.md)).

Separate `*_kr.uddp` files are no longer read. Dynamapper and `udd-cli tool validate` say to repack the Enhanced
packages.

## Enhanced Client source files

| File | What the packers take from it |
| --- | --- |
| `tileart.uop` | Item records: flags, texture windows, shaders, lights |
| `TerrainDefinition.uop` | Terrain materials and their layers |
| `GameData.uop` | `legacyterrainmap.csv`, the route from a Classic land id to a terrain material |
| `string_dictionary.uop` | Texture paths and shader names |
| `Texture.uop` | Item and ground pictures, masks and liquid inputs |
| `AnimationDefinition.uop` | Frames and speed of animated items |
| `TerrainTexture.uop` | Night maps and light sprites |
| `SystemTextures.uop` | The "missing" picture |
| `LegacyTexture.uop` | Only the position of a few pictures |
| `Interface.uop` | Gumps |
| `Paperdoll.uop` | Paperdoll frames |
| `AnimationFrame*.uop`, `AnimationSequence.uop` | Creatures and characters |
| `EffectDefinitionCollection.uop`, `EffectTexture.uop` | Particle effects |
| `MultiCollection.uop`, `Hues.uop` | Multis and hues, when there is no Classic folder |

To look into these files, use [`uocf-cli`](../../tools/uocf-cli/README.md) or
[`uoppackage-cli`](../../tools/uoppackage-cli/README.md).

A texture can be used by an item and by a terrain material at once. The packers therefore follow the record that names a
texture, never its id or the file it is in. The rules for terrain are in
[Land textures and transitions](rendering/LAND_TEXTURES_AND_TRANSITIONS.md).

To look at or change single values of a package, see
[editing tables as CSV](../../tools/udd-conv-cli/README.md#edit-tables-as-csv).
