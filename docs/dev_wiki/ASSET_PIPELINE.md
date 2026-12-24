# Asset Pipeline

This document collects the package, conversion, and inspection details that are too specific for the top-level README.

The runtime renderer consumes converted `.uddp` packages. Source Ultima Online client files are read by conversion tools, classified, packed, and then accessed by `dynamapper` through runtime package readers.

A typical map setup includes `tilemeta.uddp`, `tex_art_cc.uddp`, `tex_land_cc.uddp`, and the `mapN.uddp` and `staticsN.uddp` packages for each facet. Enhanced textures and other assets such as gumps are built as needed. Set the package directory in `runtime_assets.toml`; see the [runtime setup guide](../DEVELOPER_SETUP.md#runtime-packages-and-settings).

## Main Tools

### `udd-cli pack`

`udd-cli pack` builds runtime packages from source assets. It is produced by the `udd-conv-cli` crate.

Common commands:

- `pack-art`: pack Classic Client art from MUL or UOP sources into `tex_art_cc.uddp`. The Classic folder the art comes from must hold `tiledata.mul`; `tileart.uop` is not read.
- `pack-texmaps`: pack Classic Client land textures into `tex_land_cc.uddp`.
- `pack-ec-textures`: pack Enhanced Client static-art and terrain textures into `tex_art_ec.uddp` and `tex_land_ec.uddp`, each with its Kingdom Reborn section (see below).
- `make-kr-delta`: write `kr_delta.uddp`, the Kingdom Reborn client files the packers read as a delta over the Enhanced Client (see below).
- `pack-tilemeta`: pack Classic Client tiledata and Enhanced Client tileart metadata into `tilemeta.uddp`, with the Classic paperdoll's tables from the Classic folder (`mobtypes.txt`, `Equipconv.def`, `gump.def`) and the frame lists of animated items of both clients (`animdata.mul`, `AnimationDefinition.uop`).
- `pack-ec-tex-aux`: pack the EC support images that runtime consumers read (WorldArt hue masks, terrain-surface masks, liquid inputs) from a `tilemeta.uddp`'s texture refs into `tex_aux_ec.uddp`. The package also holds the client's missing-texture fallback and its day, night and night-sight maps (`TerrainTexture.uop`); see below.
- `pack-mobile-anims`: pack the Classic Client's mobile animations (`anim*.mul`, `AnimationFrame*.uop`) into `mobile_anim_cc.uddp`, with the client's server body routing resolved (see below).
- `pack-multis`: pack the multi definitions (the parts of houses and boats) into `multis.uddp`, from the Classic
  Client's `MultiCollection.uop`, else its `multi.mul`, compared with the Enhanced Client's `MultiCollection.uop` when
  `--ecdir` is given too, or from that file alone without `--ccdir`.
- `pack-ec-paperdoll`: pack the Enhanced Client's 3D paperdoll frames (`Paperdoll.uop`), lossless, into `paperdoll_ec.uddp`, with what each dress-layer item takes off; Dynamapper hues them with `hues.uddp`.
- `pack-radar`: generate a radar map such as `facet0X.dds` from Classic Client map and statics data.
- `pack-map`: pack Classic Client map data into a block-based `.uddp` package.
- `pack-statics`: pack Classic Client statics data into a block-based `.uddp` package.
- `pack-map-statics`: pack Classic Client map and statics packages together, sharing map dimensions discovered by the map pass.

Relative output paths and default output file names resolve against the current working
directory; absolute paths are used as given. Nothing is written into the client folders
passed as `--ccdir` / `--ecdir` unless an output path points there.

Typical Enhanced Client texture and metadata workflow:

```text
udd-cli pack pack-ec-textures --ecdir /path/to/ec --art-output tex_art_ec.uddp --land-output tex_land_ec.uddp
udd-cli pack pack-tilemeta --ccdir /path/to/cc --ecdir /path/to/ec --output tilemeta.uddp
```

Then build the auxiliary images from that tilemeta, with the same EC directory (it also reads `SystemTextures.uop` and `TerrainTexture.uop`):

```text
udd-cli pack pack-ec-tex-aux --ecdir /path/to/ec --tilemeta tilemeta.uddp --output tex_aux_ec.uddp
```

When building all EC texture outputs plus `tilemeta.uddp`, prefer the grouped form so
`tileart.uop`, `TerrainDefinition.uop`, `string_dictionary.uop` and `Texture.uop` are loaded
once for the shared EC classification pass:

```text
udd-cli pack pack-ec-textures --ccdir /path/to/cc --ecdir /path/to/ec --art-output tex_art_ec.uddp --land-output tex_land_ec.uddp --tilemeta-output tilemeta.uddp
```

For Classic facet packages that need both map and statics data, prefer:

```text
udd-cli pack pack-map-statics --ccdir /path/to/cc --map-id 0 --map-output map0.uddp --statics-output statics0.uddp
```

The conversion workflows live in `scripts/uddconv/` (Python entry points and shell wrappers).
They launch `udd-cli` through `just run-bin-release`, preserving the workspace's stable release
compiler and Cargo settings. To run a single packer from source, use
`just run-bin-release udd-cli pack <command> <arguments>`.

A package of another format version fails to load with a message to repack it. To repack a whole package folder,
run `python3 scripts/uddconv/uddconv.py all --ccdir CC --ecdir EC --output-dir OUT --no-animations`, or the same packers by
hand, in this order (`CC` and `EC` are the client folders, `OUT` the output folder; the formats are the packers'
defaults, block-compressed with Zstd where the package takes it; the Kingdom Reborn sections come from the shipped delta, or add `--krdir KR` to
`pack-ec-textures` and `pack-ec-tex-aux`):

```text
udd-cli pack pack-art --ccdir CC --ecdir EC --output OUT/tex_art_cc.uddp
udd-cli pack pack-texmaps --ccdir CC --output OUT/tex_land_cc.uddp
udd-cli pack pack-ec-textures --ccdir CC --ecdir EC --art-output OUT/tex_art_ec.uddp --land-output OUT/tex_land_ec.uddp --tilemeta-output OUT/tilemeta.uddp
udd-cli pack pack-lights --zstd --ccdir CC --output OUT/world_lights.uddp
udd-cli pack pack-hues --zstd --ccdir CC --output OUT/hues.uddp
udd-cli pack pack-multis --ccdir CC --ecdir EC --output OUT/multis.uddp
udd-cli pack pack-map-statics --zstd --ccdir CC --map-id N --map-output OUT/mapN.uddp --statics-output OUT/staticsN.uddp
udd-cli pack pack-gumps --ccdir CC --output OUT/gumps_cc.uddp
udd-cli pack pack-ec-gumps --share-with OUT/gumps_cc.uddp --ecdir EC --output OUT/gumps_ec.uddp
udd-cli pack pack-ec-tex-aux --zstd --ccdir CC --ecdir EC --tilemeta OUT/tilemeta.uddp --output OUT/tex_aux_ec.uddp
udd-cli pack pack-ec-effects --zstd --ccdir CC --ecdir EC --output OUT/effects_ec.uddp
udd-cli pack pack-ec-paperdoll --ecdir EC --output OUT/paperdoll_ec.uddp
```

`pack-map-statics` runs once per facet, `N` from 0 to 5. Check the result with `udd-cli tool validate OUT`.

### `udd-cli tool`

`udd-cli tool` inspects and edits already-built packages. It is produced by the `udd-conv-cli` crate.

Common commands:

- `info`: print package structure, logical file counts, and metadata summaries.
- `extract`: unpack atlas packages to PNG pages plus CSV metadata.
- `diff`: compare two packages or metadata CSV files.
- `replace`: replace one logical file in a path-addressed package.
- `rebuild`: rebuild a package image while preserving logical files.
- `hash-path`: compute the `xxh64` hash used by path-addressed packages.
- `export-csv`: export the atlas slots of `tex_art_cc`, `tex_art_ec` and `tex_land_ec`, or the terrain provenance of `tex_land_ec`, as CSV; no other package has one.
- `export-kdl`: write the dress-layer decisions of `paperdoll_ec.uddp` as `PaperdollOverrides.kdl` covers, named from `tilemeta.uddp`.
- `apply-tilemeta-overrides`: apply `TilemetaOverrides.kdl` (the developers' corrections to the Enhanced item flags and lights, `cc_ec_convtables/`) to a packed `tilemeta.uddp`, taking the Kingdom Reborn lights from its own Kingdom Reborn section. The packers apply the bundled file whenever they nest that section. The renderer applies the corrections to the items drawn with Enhanced or Kingdom Reborn art only; an item drawn with Classic art keeps the clients' values.
- `import-csv`: import controlled metadata edits after invariant checks.
- `validate`: decode every entry and run each package's own reader; exits non-zero on any failure.

Typical inspection commands:

```text
udd-cli tool info tilemeta.uddp
udd-cli tool extract tex_art_ec.uddp --output tex_art_ec.extract
```

### `uoppackage-cli`

`uoppackage-cli` works with modern `.uop` package files. It is produced by the `uoppackage-cli` crate.

Common uses:

- compute UOP path hashes with `hash`
- brute-force candidate virtual paths with `crack`
- replace a payload in-place by hash with `replace`
- recompress and rebuild an entire package with `rebuild`

## Current Runtime Packages

### `tex_art_cc.uddp`

Stores Classic Client land/static atlas pages plus a sparse slot table keyed by classic `art_id`. The default build is BC7 without RDO, Zstd 19 per page (since 2026-11-22: "at this point in the converter I'd always default to block compressed textures"); `pack-art --raw --zstd=19` builds the lossless RGBA8888 pages of the earlier default.

Pages are BC7 by default, or lossless with `pack-art --raw --zstd=19`. BC7 pages reach the GPU as their blocks: in the sprite atlas, and in the flat wet land art array (`classic_land_art_atlas`, `Bc7RgbaUnormSrgb`), which copies each land slot's blocks and refuses a slot off the 4x4 grid with a message to repack.

The Enhanced and KR-like views draw Classic and Enhanced art from one sprite atlas of one page format, so `tex_art_cc` and `tex_art_ec` should match: both BC7 (the default for `pack-art` and `pack-ec-textures`) or both lossless (`pack-art --raw --zstd=19` and `pack-ec-textures --art-raw --art-zstd=19`); in udd-conv-gui, the same compression for Classic Art and Enhanced Art. When they differ, that atlas is RGBA8 and every BC7 page is decoded on the CPU as it uploads (`prepare_compatible_page_upload`, `art.rs`), and a startup warning names both packages, their formats and the repack.

### `tex_art_ec.uddp`

Stores Enhanced Client static/art textures from the shared EC texture classification pass: the block-0 `WorldArt` image of each item (`Texture.uop`), which is the KR art. The default build is BC7 without RDO, Zstd 19 per page (since 2026-11-22; lossless RGBA8888 with `--art-raw --art-zstd=19`).

- **KR art only.** The official EC draws an item's KR art only when its tileart record sets `UseNewArt` (795 items; `TileMetaPackage::uses_new_art`), otherwise classic-style art. The renderer deliberately ignores that flag: it is off for almost every item, even where the client packs KR art, so the client disabled that art on purpose. Enhanced mode draws the KR art wherever a `tex_art_ec` slot exists, then the Classic art, then magenta. The project draws nothing of the EC's legacy-art set (`LegacyTexture.uop`): Classic art comes from `tex_art_cc.uddp`. On the plain clients 13,311 statics have a KR slot (all of them also have Classic art) and 23,216 have Classic art only.
- **Stand-ins for an effect.** For items the client shows by a particle effect alone, whose records name a blank texture, `pack-ec-textures` also packs the painted pictures `Texture.uop` holds under the items' numbers ([UDDP_FORMATS.md](UDDP_FORMATS.md) §2). It reads the items' frames from `AnimationDefinition.uop` and, for the pictures no record's window fits, the place of the Classic picture from `LegacyTexture.uop`; without these two files the package has no stand-ins and the renderer draws those items from Classic art. The pictures are repaired as they are packed, unlike all others (`stand_in_repair.rs`: the waterfalls, lava falls, bursts and swamp ripples, not the bubbles), so that their tiles join and blend into the Enhanced land; a package packed before 2026-12-24 has to be packed anew (`pack-ec-textures`) to show them.
- **Renderer fallback in Enhanced mode:** KR slot, then the `tex_art_cc` art at classic scale, then the client's magenta `missing.tga` (the reserved slot of `tex_aux_ec`).

### `tex_land_ec.uddp`

Stores representative terrain images and required terrain provenance metadata. The package preserves how `TerrainDefinition` material entries, aliases, selected texture ids, and canonical packed slots relate to each other, and `metadata/source_materials.json` keeps every material's items for the tools. The renderer reads a material's items only through the roles below; the package has no terrain layer table.

EC land materials are role-based, not single-texture records. The runtime lookup table currently uses these material roles:

| Role | Meaning | Default / bump item | Water item |
|------|---------|---------------------|------------|
| `0` | base colour | 0 (colour A, the primary) | 1 (fallback colour, the primary) |
| `1` | detail | 1 (colour B) | - |
| `2` | mask/alpha | 2 (blend alpha) | - |
| `3` | normal | bump only: 3 (luminance bump, du/dv) | 0 (distortion du/dv) |
| `4` | animated liquid / environment map | bump only: 4 (environment map) | 2 (main colour) |

A bump material with both roles 3 and 4 present has the top bit of its role 0 page index set (`LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT`, render/assets/land.rs and land/land_bindings.wesl): the land shader reads roles 3 and 4 only for tiles that carry it.

The source item behind each role depends on the material's layer class, which comes from its shader name (`TerrainLayerClass`; `UOWaterTerrainLayer`/`UOWaterShader` water, `UOBumpMapTerrainLayer` bump, anything else default). Positions are the client's (`docs/client_research/ghidra-terrain-layers/results/uosa_terrain_layers.md`); names and stretch never pick a layer, and stretch is only a UV divisor. Default and bump colour is `item0 * a + item1 * (1 - a)` with `a` from item 2; item 3 of a default material is never read. The bump material (8, snow) adds item 4, the environment map, over the lit colour, its coordinates the camera-space reflection vector moved by item 3's du/dv and its colour scaled by item 3's luminance, as the client's stages 4 and 5 do (`sample_ec_bump_environment` in `land/sampling.wesl`). Edge softness is the material's `coverage_exponent` (0: hard edge, point filtering; larger: soft, bilinear), not a KDL policy.

The default build is the lossy one, BC7 without RDO at Zstd 19 (9.0 MB against 17.2 MB lossless; since 2026-11-22), and reaches the GPU as BC7 blocks; `--land-raw --land-zstd=19` builds the lossless RGBA8888 pages. Classic land has no lossy build. Format details are in [UDDP_FORMATS.md](UDDP_FORMATS.md) section 2.4.

Role 3 images (the water du/dv maps and the bump layer's luminance bump) are stored in the same UDDP page-atlas infrastructure as visible EC land textures, either as RGBA8888 pages or BC7/BC7-RDO GPU payloads depending on the package build. Do not assume a separate atlas exists at runtime. Original-client DDS files are source evidence only: for example, `01000013.dds` (the water du/dv, also the bump layer's item 3) is `256x256` unsigned DXT1, not a signed bump or BC5/ATI2 format. The renderer reads its red and green as the du/dv offsets, unexpanded, and its blue as the luminance; no land material has a tangent-space normal map.

### The Kingdom Reborn sections

The Kingdom Reborn data lives in the Enhanced packages: `tex_land_ec.uddp`, `tilemeta.uddp`, `tex_art_ec.uddp` and `tex_aux_ec.uddp` each hold the Kingdom Reborn package of their layout, nested whole in one entry (`kr/package.uddp`, [UDDP_FORMATS.md](UDDP_FORMATS.md) section 2) and read in place. `pack-ec-textures` writes the land, item art and (with `--tilemeta-output`) tile data sections, `pack-ec-tex-aux` the material texture section (it needs `--ccdir`, and reads the Kingdom Reborn tile data from the `tilemeta.uddp` section), and `pack-tilemeta` the tile data section when given both `--ccdir` and `--ecdir`; the GUI's Enhanced Art, Enhanced Land, Auxiliary Textures and Tile Metadata jobs do the same. The earlier standalone packages `tex_land_kr.uddp`, `tilemeta_kr.uddp`, `tex_art_kr.uddp` and `tex_aux_kr.uddp` (and `pack-kr-land`, which wrote them) are gone: Dynamapper warns about them and does not read them, `udd-cli tool validate` fails them, and both say to repack the Enhanced packages.

The packers do not need the Kingdom Reborn client. They rebuild its files from `lib/uocf/assets/kr/kr_delta.uddp` (`make-kr-delta`, 2.6 MB; see `lib/uocf/assets/kr/README.md`) over the Enhanced Client of `--ecdir`, in a work folder beside the output that is removed afterwards. The delta stores the data files whole and only the textures that differ from the Enhanced Client's beyond their threshold (`TextureUse::threshold`, below: 48 of the 9,348 of KR's `Texture.uop` on the shipped clients); every other texture is rebuilt as the Enhanced Client's. `--krdir KR` reads a Kingdom Reborn client folder instead and `--kr-delta FILE` another delta; a client folder is first turned into a delta in memory and rebuilt the same way, so both give byte-identical packages. Because the rebuilt textures within the threshold are the Enhanced Client's, every such texture measures a difference of 0 in the comparisons below, and the overlays list them with 0 rather than their measured re-encode noise. That includes the 51 items the art section holds for another reason than their image (another texture, or no Enhanced Client record): it keeps KR's tileart, offsets and descriptors for them, drawn with the Enhanced Client's pixels where the texture is within the threshold.

The Kingdom Reborn land uses the Enhanced land's options (formats, upscale passes, routing tables); `pack-ec-textures --kr-land-report FILE` writes the client of each of its terrain definitions, textures and routes.

#### The Kingdom Reborn land

The land section of `tex_land_ec.uddp`. It has the `tex_land_ec.uddp` layout and is built by the same packer with the Enhanced land's options (its page format, the same upscale passes), so Dynamapper draws it through the Enhanced terrain path. Like the item sections it is an overlay over the package holding it: of its textures it packs only those whose image differs from the Enhanced Client's of the same id by more than `KR_IMAGE_EQUIVALENCE_THRESHOLD` (`image_difference`, below), or that the Enhanced land lacks, and draws the others from the Enhanced land's pages at the Enhanced land's slots, upscaled and encoded as the Enhanced land packed them ([UDDP_FORMATS.md](UDDP_FORMATS.md) section 2). The listed textures, colour and normal maps alike, are the same images, so the land draws as a full section would, within the threshold. Its definitions, provenance and routes are complete. On the shipped clients 32 of its 207 textures differ (by 17 to 127 levels) and are packed, on 2 pages; the other 175 are rebuilt as the Enhanced Client's and listed with 0. The section is 3.9 MB, against 17.4 MB for the full land it replaced. Each input comes from the Kingdom Reborn client (2.53.0.2) where it has one, and from the Enhanced Client where it does not:

- definitions: KR's `TerrainDefinition.uop`, its alias flags moved to the Enhanced Client layout, then the Enhanced Client materials KR lacks. On the shipped clients: 191 KR definitions (140 differ from the Enhanced Client's, mostly in alias counts and coverage exponents) and 10 from the Enhanced Client.
- textures: an id a KR definition uses comes from KR's `Texture.uop`, an id only Enhanced Client definitions use from the Enhanced Client's; an id missing there comes from the other client. On the shipped clients 198 come from KR and 9 from the Enhanced Client (none of them for a KR definition); texture 1000003 is used by both clients' definitions and KR's image is packed.
- routes: KR has no `legacyterrainmap.csv`. Its Classic land routes are the ones measured on its facets (`lib/uocf/assets/kr/mappings.bin`, `KrLandMap::shipped_verified`, 1556 land ids). They replace the Enhanced Client's routes of those ids in `metadata/legacy_terrain_map.csv` and are dropped from the embedded `TerrainTranscode.kdl`, which the runtime reads over the csv (520 of its ids dropped, 149 kept). Other land ids keep the Enhanced Client's routes.
- KR's grunge texture, as the optional `textures/grunge.rgba8888` entry, its size in a versioned header ([UDDP_FORMATS.md](UDDP_FORMATS.md) section 2), read by the Client Grunge shader setting, when it differs from the Enhanced Client's image of the id by more than the threshold (on the shipped clients it does, by 19.75 levels). Without the entry, Dynamapper falls back to the Enhanced Client's image in `tex_aux_ec.uddp`.

The packer logs the client of every definition, texture and route and a summary line; `--kr-land-report FILE` writes them to a file. Dynamapper draws it under the "Kingdom Reborn (in tex_land_ec.uddp)" land source in Preferences (`land_texture_source = "kr"` in `graphics.toml`); the shader presets never choose a land source, and the art source stays Classic or Enhanced. Without the section, the Kingdom Reborn source falls back as a missing `tex_land_ec.uddp` does, and startup logs it.

#### The Kingdom Reborn items

The sections of `tilemeta.uddp`, `tex_art_ec.uddp` and `tex_aux_ec.uddp`. They have those layouts and are built by the Enhanced packers, the art in the Enhanced art's page format (BC7 by default) and the material textures in the Enhanced material textures' format (BC7 by default: `kr_aux_options`), with the Classic `tiledata.mul` and `radarcol.mul` of `--ccdir` for the tile data, as `pack-ec-textures` takes them.

Most of KR's item world art is the Enhanced Client's: every entry of KR's `Texture.uop` is in the Enhanced Client's under the same name, byte-identical or the same image re-encoded (the same extent, DDS format and header, other DXT blocks), and most KR records sample it as the Enhanced records do. So the two image sections are overlays over the package holding them: they hold only what KR draws differently and list the rest with its measured difference ([UDDP_FORMATS.md](UDDP_FORMATS.md) section 2). Each is packed together with its package, from the same `--ecdir`, so an overlay always reads through the build it was measured against.

- tile data (`tilemeta.uddp`): KR's `tileart.uop` (its record version 3 read by `uocf`, which moves its flags to the Enhanced layout), with every record byte for byte in `metadata/tileart_records.bin`, so no KR field is lost: its texture refs, shaders, techniques and tweaks (the acid's scroll is ten times the Enhanced Client's), item lights and sampling starts. The sampling starts follow the trims of the art each item is drawn from. Its item animations are those of the Classic `animdata.mul`; the Enhanced table is empty.
- item art (`tex_art_ec.uddp`): the KR items whose block-0 world art differs from the Enhanced Client's (`kr_items::compare_world_art`): the Enhanced Client has no packed world art for the item, or its record names another texture, window or draw offset, kind (tile type, the rotated flag, the liquid's primary role) or sprite descriptor (but for the legacy window, the window of the item's legacy art, which the slot never draws; the record keeps it in the tile data section), or the shared image differs where the item draws it beyond its threshold (`TextureUse::threshold`, below). Trimmed of transparent borders only. The Enhanced records are compared after taking KR's world-art window: 215 Enhanced records (among them the statuettes from 0x20C8, the bird 0x20EE, the ostard 0x2135, the wisp 0x2100 and the death vortex 0x3789) name the same image at the same scale as KR's but carry their legacy window, which the Enhanced Client never reads (it draws their legacy art, as they lack `UseNewArt`), while KR draws world art through its own, fitted to the figure (`docs/client_research/world-art-windows`). Every packer that loads the Enhanced Client with a KR source gives those records KR's window and draw offset (`kr_items::adopt_kr_world_windows`), so the Enhanced art draws them through it too and the KR section leaves them to it. On the shipped client 241 of the 13,053 items with world art differ (190 by image, 38 the Enhanced Client lacks, 13 by texture): 240 slots on 1 page, 1.5 MB (one item's texture is absent from KR's `Texture.uop` and gets no slot); the other 12,812 items are drawn from `tex_art_ec.uddp`. The full package held 13,052 slots on 9 pages, 58 MB.
- material textures (`tex_aux_ec.uddp`): of the material inputs KR's refs name (masks, noise, water maps), its `missing.tga`, atmosphere maps and light textures, those whose image differs from the Enhanced Client's by more than the threshold or that `tex_aux_ec.uddp` lacks. On the shipped client 22 of 664 keys, 0.9 MB (the full package: 646 textures, 5 MB); the 9,152 refs to KR's legacy art (`TileArtLegacy`) are not packed, as for the Enhanced Client (the renderer draws Classic art from `tex_art_cc.uddp` instead; KR's `TileArtLegacy.uop` holds only its TGA sources, a package the KR client never mounts), and 6 ids KR's `Texture.uop` lacks alias the missing texture.

A world-art texture is measured as its items draw it (`kr_items::TextureUse`). One that items draw only as sprites, through their block-0 windows, is measured through each of those windows with `visible_difference`, its largest result counting, against `KR_SPRITE_EQUIVALENCE_THRESHOLD`, 17 levels; any other (the terrain and material textures from id 2,000,000, a texture some record uses as a mask or other non-primary item, and the land, material and light textures of the other sections) is measured whole with `image_difference` against `KR_IMAGE_EQUIVALENCE_THRESHOLD`, 8 levels. Images of other extents are never equivalent. `image_difference` decodes both images to RGBA8888 and takes the larger of the mean absolute colour difference over the texels both draw (alpha above zero) and the mean absolute alpha difference over all texels, in 8-bit levels. `visible_difference` measures what is seen instead: it premultiplies each image by its alpha (a nearly clear texel shows only that share of its colour), averages each texel with its neighbours (a 3x3 box, which cancels DXT re-encode noise: a re-encode moves texels within a 4x4 block but keeps their mean) and divides the summed colour and alpha differences by the coverage. On the shipped clients 98% of the shared world-art textures differ by under 5 levels by `image_difference`, and side by side every texture up to 8 differs only on DXT block edges and alpha fringes. The textures KR draws differently, its terrain and material textures (grass, dirt, forest, cobbles, cave floor: 1000003, 1000006, 1000017, 1000045, 2000010 to 2000280, 2001540), differ by 19.7 to 127 levels across the whole image. Between 8 and about 28 some small or translucent sprites (the rune stones 3676 to 3688, the gas traps 4410, morning glories, gems, arcane circles) are still re-encode noise, and no threshold on `image_difference` separates them from a real change; through their windows `visible_difference` puts those 46 items at 3.1 to 15.5 (the glowing runes highest) and the real changes at 18.4 and above, so 17 separates them (2026-11-17, `kr-art-diff` study). Of the 9,348 entries of KR's `Texture.uop`, 8,425 are world art drawn only as sprites; the delta stores 48 (78 under the whole-image threshold alone). The highest whole images left are world art 3258 (7.86 levels) and material texture 20009080 (7.75); the lowest kept material texture is 20003203 (8.02).

An Enhanced item that borrows another item's world art (its block-0 texture is not its own id) through a window copied from its legacy window, and lacks `UseNewArt`, has a window no client reads: the Enhanced Client draws its legacy art. When that window cuts more than `COPIED_WINDOW_MAX_CUT_SHARE` (2%) of the image's alpha, the item gets no `tex_art_ec.uddp` slot and the Enhanced art source draws its Classic art, in every style. On the shipped Enhanced Client it hits the ship pieces 0xA432 and 0xA440 (30.6% cut) and the orchids 0xA645 to 0xA648 (52.9%); the glow pieces 0xA1FE to 0xA201 lose nothing and keep their slots. Without a KR source it also hits 0x25A6 (9.5%) and 0x25F8 to 0x25FC (15.7 to 23.0%), whose KR windows the adoption above otherwise gives them.

The packer logs both comparisons: a histogram by difference, every item and texture it keeps with the reason or difference, and every image it leaves with its measured difference.

Under the Kingdom Reborn land Dynamapper draws through them the statics that continue the land (grass, dirt, snow, swamp, lava, water and the other liquids), so they match KR's land: an item the overlay holds from the KR art page, any other from the Enhanced art atlas, with KR's tile data either way. An item neither package draws keeps the Enhanced Client's data and is logged. The art source of the other statics is unchanged. Without the three sections those statics keep the Enhanced Client's data, and startup logs it (an error when the Kingdom Reborn land is the selected source). A section that is not an overlay (no `metadata/ec_equivalents.bin`) is refused with the message to repack.

### `gumps_cc.uddp` and `gumps_ec.uddp`

Paperdoll equipment gumps go to lossless atlas pages; every other gump is a single payload, lossy by default (since 2026-11-22; lossless RGBA8888 with `--raw`): BC1 for Classic (`pack-gumps`, 20.4 MB against 45.1 MB) and BC7 for Enhanced (`pack-ec-gumps`, 33.7 MB against 83.5 MB), which keeps the soft shadows of the Enhanced gumps that BC1 would round away. The Enhanced gumps in the Classic colour space, the 2216 Classic gumps Interface.uop repeats and its 34 empty gumps, take BC1 there too (2246 gumps: the body gumps 12-15 stay RGBA8888) (2026-11-06; all BC7 was 40.5 MB). `pack-ec-gumps` reads only Interface.uop, not the EC client's `gumpartLegacyMUL.uop`, and needs no Classic files. `pack-gumps` reads one client folder, `--ccdir` (the Classic client) or `--ecdir` (the copy of the Classic gumps the Enhanced client ships, `gumpartLegacyMUL.uop`), not both, as the converter GUI's Classic Gumps card chooses it (Classic by default); a folder without gumps is an error naming it, never filled from the other client (the user, 2026-11-27). Layout: [UDDP_FORMATS.md](UDDP_FORMATS.md) section 2.3.

Both packers trim each atlas gump to its drawn texels and record its offset in the original canvas, so the pages hold no empty margins (on the shipped clients one page in each package, where untrimmed gumps took 19); a view of one gump pads it back to its canvas. `pack-ec-gumps` also bakes the Enhanced paperdoll's drawn rule into the alpha of the paperdoll equipment and body gumps (the user, 2026-11-06), before the upscale passes and the `--share-with` check: a texel off texel 0's colour that isn't pure black is opaque, every other texel transparent black, and the unused glow of gumps 50322 and 60322 is dropped. Dynamapper then composes the Enhanced gump paperdoll, like the Classic one, by alpha blending.

`gumps_ec.uddp` comes in two modes, both supported (the user, 2026-11-06: "i'd keep the ability to both share cc gumps and pack them into ec gumps file"):

- **Standalone**, the `pack-ec-gumps` default: it stores the Classic gumps Interface.uop repeats, and needs no other package.
- **Shared**, `pack-ec-gumps --share-with <gumps_cc.uddp>`: it leaves out each single gump that `gumps_cc.uddp` draws the same (colour under fully clear texels aside, except on the paperdoll body gumps) and lists it with a hash of the `gumps_cc` image. On the shipped clients that is 2216 gumps: 69.0 MB against 83.5 MB lossless, and 27.1 MB against 33.7 MB for `--bc7` sharing with a `--bc1` `gumps_cc`. It also leaves out and lists each paperdoll equipment gump `gumps_cc.uddp` has at the same size, before the bake and the upscale passes, whatever the pixels (the user, 2026-11-25): Interface.uop's copies differ by a 5-bit colour step or a few dark fringe texels at most. On the patched Enhanced client (2026-11-25) that is 1298 of its 1306 paperdoll gumps, keeping the 8 Enhanced-only ones, and the lossy package went from 35.8 MB to 32.8 MB. The packer logs how many single and paperdoll gumps it shared, how many it kept, and how many single gumps it kept because the `gumps_cc` copy is the same gump through a lossier format (a lossless `gumps_ec` sharing with a lossy `gumps_cc` keeps nearly all of them). A shared `gumps_ec.uddp` needs that `gumps_cc.uddp`, or the Classic client gump files, beside it to show those gumps; `udd-cli tool validate` checks them against the `gumps_cc.uddp` in the same folder, or notes the dependency when there is none.

`scripts/uddconv/uddconv.py` (`all` and `ec-gumps`, and the `uddconv_*.sh` wrappers, which pass their arguments on) packs shared by default with the `gumps_cc.uddp` in its output folder, which `all` builds first, and standalone when there is none; `--no-gump-sharing` packs standalone. `uddconv_upscaled.py` packs standalone: its Classic and Enhanced gumps take different upscale passes, so none would draw the same. The converter GUI also provides Classic and Enhanced gump jobs, with sharing or standalone output options.

Dynamapper loads both packages when `load_gumps` is on and picks one by the "Gumps and paperdoll" preference (`graphics.gumps_and_paperdoll`, Classic by default), for single gumps and paperdoll layers alike. Like the art and land texture sources, it is chosen in Preferences, never by the shader preset: presets set shader settings only (the user, 2026-11-07; before that, from 2026-11-06, the preset picked the gumps).

- **Classic** shows `gumps_cc.uddp` only. When that package is missing or fails to load, the Classic client's own gump files under `udd_path` (`gumpidx.mul`/`gumpart.mul` or `gumpartLegacyMUL.uop`) stand in for it. With neither, Classic shows no gumps.
- **Enhanced** shows `gumps_ec.uddp`, and falls back to the Classic source above only for ids `gumps_ec.uddp` lacks. A gump that `gumps_ec.uddp` has but cannot decode is logged as an error, with no fallback. Without `gumps_ec.uddp`, the Classic source serves both choices.

The preference can change at runtime, and open gump and paperdoll windows redraw from the new choice's package. The startup log names the package that serves each choice.

A shared `gumps_ec.uddp`'s left-out gumps are among the ids it lacks, so the Classic source draws them. The first time it serves one as an Enhanced gump, Dynamapper checks the image's hash against the one `gumps_ec.uddp` lists. A mismatch still draws the gump; the first is logged as a warning naming the gump and saying the Classic source is not the `gumps_cc.uddp` that `gumps_ec.uddp` was packed against, later ones at debug level with a count. When no Classic source is loaded, a startup warning gives the number of shared gumps that won't show.

`gumps_ec.uddp` is packed from the Enhanced client's `Interface.uop` only. That client's `gumpartLegacyMUL.uop` is not used: every id in it is also in `Interface.uop`.

### `tex_aux_ec.uddp`

Stores the non-base support images that tileart refs name and that a runtime consumer reads: sprite hue masks, static terrain-surface masks and EC item liquid inputs. All of them are WorldArt images from `Texture.uop`, keyed by texture id. The default build is BC7 without RDO, Zstd 19 each (since 2026-11-22; lossless RGBA8888 with `--raw --zstd=19`).

- **No legacy-art images.** TileArtLegacy and TileArtEnhanced refs are not packed. They are the EC's legacy-art mode, which the project does not convert; Classic art comes from the Classic Client files (`tex_art_cc.uddp`).
- **The client's fallback image.** When a texture request returns no data, the client draws `Data\SystemTextures\missing.tga` instead. The package carries that image once under a reserved id, and each referenced id that `Texture.uop` lacks is an alias slot of it.
- **Lookup.** `TexAuxEcPackage::slot_for_texture_id` and `load_rgba` return the magenta image for an absent id, as the client does. Layout details are in [UDDP_FORMATS.md](UDDP_FORMATS.md) section 2.5.
- **GPU upload.** A package whose every texture is BC7 (the `pack-ec-tex-aux` default) reaches the auxiliary array as its blocks, `Bc7RgbaUnorm`: linear, as the RGBA8 array is, 25 MiB against 100 MiB for the 400 layers of the shipped data. The atmosphere maps and light textures, which the packer always stores lossless, do not count: the night composite and the light sprites upload them as images of their own, outside the array; the missing-texture image does, since the array holds it. A package that mixes formats, or an Enhanced package and its Kingdom Reborn section of different formats, is decoded to RGBA8 with one warning naming it. Sprite hue-mask crops keep their source blocks: a crop's shelf rect covers the blocks around it and its lookup record points at the crop inside them. A crop tile at least 254 texels wide that starts off the 4x4 grid would not fit a layer that way and is re-encoded at load; the shipped data has none.

### `tilemeta.uddp`

Stores dense land/item metadata tables used by the runtime to merge Classic Client tiledata with Enhanced Client metadata and sidecars.

The Classic gump paperdoll reads it as the Classic client does (`DrawPaperdollGumpLayers`, [cc_tileart study](../client_research/ghidra-cc-tileart/results/cc_tileart.md#31-paperdoll-and-equipment-gumps)): the item's anim from tiledata, or from tileart's appearance for the UOP-frame bodies of `mobtypes.txt` and for an item whose "animation by body" filter matches the body; then the gump from `Equipconv.def`, + 10000 for a woman when that gump exists, and `gump.def` for a gump that does not. The tileart filters are in `metadata/item_definitions.bin`, the Classic folder's three tables in `metadata/classic_paperdoll.bin` ([UDDP_FORMATS.md](UDDP_FORMATS.md) section 2). The Classic and Enhanced `tileart.uop` records are the same (37,756 entries, 2026-11-27), so the Enhanced folder's tileart serves the Classic rule.

The items that animate have their frame lists and intervals in `metadata/item_animations.bin`, those of the Classic `animdata.mul` and of the Enhanced `AnimationDefinition.uop` apart, as each file gives them ([UDDP_FORMATS.md](UDDP_FORMATS.md) section 2); the renderer plays them on the statics ([STYLE_RULES.md](rendering/STYLE_RULES.md) section 1).

Each EC texture ref carries the shader input it feeds (`stable_role`), taken from the block's shader name and the item position, as the client binds them; file names are not read.

### `mobile_anim_cc.uddp`

Stores the Classic Client's mobile animation frames and, resolved at pack time, what the client draws for each server body: the packer replays the client's routing (`Body.def` once, `Bodyconv.def`, the `mobtypes.txt` UOP flag, the action layout and the stand, walk and run actions) on the Classic folder's tables and writes one record per body that reaches frames (`metadata/bodies.bin`), so the reader only looks a body up. The routing code and its client references live in `udd_conv::animation::mobile_anim_cc::body_table`; a changed table needs a repack, and a package from before the body table is refused with the message to repack. Layout in [UDDP_FORMATS.md](UDDP_FORMATS.md) section 3.

```text
udd-cli pack pack-mobile-anims --ccdir /path/to/cc --strides-from mobile_anim_cc.uddp --output mobile_anim_cc.uddp
```

### `paperdoll_ec.uddp`

Enhanced gumps and paperdoll use the Enhanced paperdoll frames when available. The `window.enhanced_paperdoll` setting can select the older gump paperdoll instead; it is also the fallback when the frames package is unavailable. Classic uses the gump paperdoll. The shader preset doesn't change either. For wearable ordering and per-user overrides, see [the paperdoll notes](../agent_notes/ec_paperdoll_robe_override.md).

Stores the frames the Enhanced Client's paperdoll draws (`ECPaperdollTexture::Build`): the male and female sets of `Paperdoll.uop`, decoded losslessly with their partial alpha, plus what hueing them needs besides the hue tables (hue masks and palette shadow statistics); the tables are those of `hues.uddp`, the single hue source, which holds the `Hues.uop` tables exactly when packed from the Enhanced client. It holds frames only; which frame an item draws, and in which order, comes from the item definitions in `tilemeta.uddp` (`metadata/item_definitions.bin`, tileart records by entry name) and the shared lookup `uocf::enhanced::paperdoll`, which the uocf editor runs on the client files. Lossless Zstd 19 by default: 8.2 MiB for EC 2024. Layout in [UDDP_FORMATS.md](UDDP_FORMATS.md) section 5.

```text
udd-cli pack pack-ec-paperdoll --ecdir /path/to/ec --output paperdoll_ec.uddp
```

## Enhanced Client Source Inputs

Enhanced Client source packages are not a single asset stream. The current packers read and classify content from a mixed set of UOP inputs.

Ownership and linkage sources:

- `tileart.uop`: EC static/art metadata, including sampling windows, shader/type hints, ownership, entry-specific flags, and surface-like records.
- `TerrainDefinition.uop`: EC land/material semantics, selected textures, aliases, and runtime slot/provenance relationships.
- `string_dictionary.uop`: shared EC string resource used for path and shader-name resolution.

Shared or support texture pools:

- `Texture.uop`: shared texture pool used by both EC land and EC static-art classification.
- `LegacyTexture.uop`: classic-style shared texture pool of the EC's legacy-art mode. No package holds an image of it (`tex_art_ec`, `tex_land_ec` and `tex_aux_ec` take `Texture.uop` only; `tex_art_ec` reads where a few of its pictures stand, for the stand-ins); Classic art and land come from the Classic Client files.
- `SystemTextures.uop`: client system images; `missing.tga` is packed into `tex_aux_ec` as the missing-texture fallback.
- `TerrainTexture.uop`: land support-resource pool. Package origin alone does not prove land ownership.
- `EffectTexture.uop`: mixed effect-resource pool containing image and non-image resources.
- `Paperdoll.uop`: the 3D paperdoll frames, two AMOU sets (`build/paperdoll/000001/00.bin` male, `01.bin` female), packed into `paperdoll_ec.uddp`.

Important rule:

- ownership matters more than raw id range or source package name. A texture id can legitimately appear in both `tex_art_ec` and `tex_land_ec` when different semantic sources require it.

## Current EC Classification Notes

- `TerrainTranscode.kdl` maps Classic Client land ids to EC material ids, over the client's own `legacyterrainmap.csv` routes. It lives in `tex_land_ec.uddp`: the packer always embeds it as `metadata/transcode.bin` (the copy shipped with the tools, or the one given with `--land-transcode-kdl`), and the runtime reads only that copy. Dynamapper reads no loose copy, so an edit takes effect after a repack, and a package without the table fails to load with a message to repack it.
- EC terrain materials come from `TerrainDefinition.uop`. Reviewed layer-texture substitutions it does not carry live in `EcTerrainOverrides.kdl` (currently none: the file has no entries). Like the routing table, it lives in `tex_land_ec.uddp`: the packer always embeds it as `metadata/terrain_overrides.json` (the copy shipped with the tools, or the one given with `--land-terrain-overrides-kdl`), Dynamapper reads no loose copy, and a package without it fails to load with a message to repack it. Liquid motion and edge softness come from the UOP (tweaks, `coverage_exponent`), so the file has no liquid or policy nodes. The hand-written `TerrainDefinition.kdl` from before the UOP was parsed, and its audit commands, were removed.
- `TerrainTranscode.kdl` began as a KDL transcription of `TerrainTranscode.json` from a third-party client (stefanomerotta's UOClient `FileConverter/Content/`). That JSON is not in this repo; a reference copy sits in the git-ignored `old/compare_impl/`.

## CSV Editing Notes

CSV export/import is intended for inspection and controlled metadata edits, not as the runtime storage format.

Runtime packages remain binary-first:

- `.bin` metadata inside `.uddp` packages is authoritative.
- CSV is a tooling surface layered on top of binary package metadata.

CSV import is intentionally strict. It rejects edits that would break package invariants, including:

- changing the set of present slots
- changing slot kinds
- introducing out-of-bounds rectangles
- producing inconsistent `tex_land_ec` canonical terrain mappings

Use [LAND_TEXTURES_AND_TRANSITIONS.md](rendering/LAND_TEXTURES_AND_TRANSITIONS.md) together with [UDDP_FORMATS.md](UDDP_FORMATS.md) for the current EC land/art classification direction. The first document explains the semantic ownership split; the second documents package schemas.
