# tex_aux_ec: what it packs, and the PRIMARY_SELECTED flag

`tex_aux_ec.uddp` holds the support images of Enhanced Client (EC) items: every image a block-0 material reads besides its
primary one. This note says which refs count as primary, why the rest are packed as they are, and which images the
client itself lacks. The packer is `lib/udd-conv/src/textures/tex_aux_ec.rs`, the flag is set in
`lib/udd-conv/src/metadata/tilemeta.rs`.

## What is packed

`udd-cli pack pack-ec-tex-aux` takes every tilemeta texture ref that is not `PRIMARY_SELECTED` and whose family is in
`TEX_AUX_EC_PACKED_FAMILIES` (WorldArt only) and decodes it from `Texture.uop`. Slots are keyed by the texture number
alone.

- **TileArtLegacy and TileArtEnhanced refs are skipped.** They are the EC's legacy-art mode, which the project does not
  convert: Classic art comes from the Classic files. Packed, they were 38,771 of 39,620 slots (80 MB, against 6.3 MB
  without them), and they shadowed WorldArt images of the same number: 1401 came out as a 64x64 legacy image instead of
  the 256x256 WorldArt one.
- **Readers in Dynamapper:** the item liquids (`UOWaterShader` samplers 0, 2 and 3), the static terrain surfaces
  (`UOStaticTerrainShader` samplers 1 to 3) and the sprite hue masks (`UOSpriteShader` sampler 2). All read block-0
  WorldArt refs and check the slot's logical family.
- **`metadata/water_primary_extents.bin`:** sorted little-endian `u32 [texture_id, width, height]` rows with the full
  size, before any upscale, of the primary images of block-0 `UOWaterShader` items. `UOTileArt::BuildImageWindowQuad`
  (`0x459b00`) divides the authored pixel window by the full primary size, which neither the trimmed crop nor a mask of
  another number proves: item 7379 has a 64x28 packed crop and a 64x64 primary. The pixels stay in `tex_art_ec`.

The night maps and the light textures of `TerrainTexture.uop` are in the package too, under reserved keys
([UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md#9-tex_aux_ecuddp)).

## Which ref is primary

A support ref must never carry `PRIMARY_SELECTED`, or its image is left out of this package.

- **Block 0 (the EC art).** Primary is the item at the shader's primary position, 1 for `UOWaterShader` and 0 otherwise,
  when it names the item's `ec_texture_id`. The number alone is not enough: terrain statics reuse their base number on
  another sampler (stone roofs 1364.. on sampler 2). Flagging by number left those refs out and cost 51 owners their
  whole `UOStaticTerrainShader` graph: roofs, carpets 2749.., wood floors 9253.., the sunken log 12878.
- **Blocks 1 and 2 (the TileArtLegacy and TileArtEnhanced sets).** An item with the same number is that set's counterpart
  of the primary image and stays primary. `main_ec_texture_id_role_aware` relies on it: without it 8 owners fall to the
  20000000 grunge image (4039, 6373..).
- **Water.** `UOWaterShader` binds the surface at position 1 and the bump map at position 0. Taking position 0 as primary
  was wrong for 155 owners (4651.., 5701, 7367..).
- **File names never give a role.** `UOSA.exe` reads only the block's shader and the item's position
  ([uosa_texture_roles.md](../client_research/ghidra-texture-roles/results/uosa_texture_roles.md), section 5). A rule on
  `"_n"` matched 85,504 refs and none was a normal map (`01000045_noise`, `_NO_DRAW`, `_nautilus`).

## Images the client lacks

When a texture request returns no data, the tile material builder of `UOSA.exe` (`FUN_0045cd80`, at `0x0045ddf8` and
`0x0045e42e`) asks again for `Data\SystemTextures\missing.tga`, a 256x256 opaque magenta pattern. A decode failure falls
back to Gamebryo's default texture instead.

The package does the same. It stores `missing.tga` once under `TEX_AUX_EC_MISSING_TEXTURE_ID` (`u32::MAX`), and each
absent id is an alias slot of it (`TEX_AUX_EC_SLOT_FLAG_MISSING_SOURCE`), so a normal lookup returns the magenta image.
The canonical client lacks 19 of the support ids; 9 of them are bindings of
[sprite hue masks](ec_hue_palette_conversion.md#sprite-mask-crops-and-auxiliary-coverage).

An item whose EC world art is absent is a different case: see
[the artwork fallback](ec_sprite_descriptor_geometry.md#kr-only-artwork-and-runtime-fallback).

## Two EC clients

`_Ultima Online Enhanced` is the canonical client and the one the Ghidra studies analyse. `_Ultima Online Enhanced fp` is
a fully patched, newer copy with larger tileart, Texture and LegacyTexture archives. A package built from one is not a
baseline for the other: their LegacyTexture images differ even at the same ids (4072.., 41718.. have other sizes).

## Inventories

No inventory is kept in the repository (the owner census alone is a 37.7 MB CSV). Rebuild them from the clients:

```sh
udd-cli pack audit-ec-material-refs --ccdir <CC> --ecdir <EC> --output /tmp/ec_material_owner_refs.csv
udd-cli pack inventory-ec-support-textures --ccdir <CC> --ecdir <EC> --terrain-output /tmp/terraintexture_inventory.csv \
  --effect-output /tmp/effecttexture_inventory.csv --summary-output /tmp/ec_support_texture_summary.md
udd-cli pack report-ec-material-baseline --ccdir <CC> --ecdir <EC> --output /tmp/ec_material_baseline.md
```

The census has one row per tileart texture item and per terrain-definition layer. The ignored test
`tools/udd-conv-cli/tests/ec_material_refs_client.rs` checks it against tilemeta on real clients (`UO_CLIENT_ROOTS`). The
`speculative_role` column of the baseline report is a guess from file names, which the trace above disproves: do not
route by it.
