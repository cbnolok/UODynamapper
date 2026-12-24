# A terrain material's fourth image is not a normal map

Which authored image of an EC terrain material may be read as what, and why a land effect can be switched on and show
nothing. What each control of the shading window needs (profile, style, light) is said in its tooltip,
`dynamapper/src/ui/dialogs/shading/tips.rs`.

**The role of an image comes from the layer class and the position, never from its index alone or its name.** Of the 201
terrain definitions, 192 are `UODefaultTerrainLayer`, eight `UOWaterTerrainLayer` and one `UOBumpMapTerrainLayer` (snow,
material 8).

- **Default layers** draw their first three images: two colours and a blend mask. The client's driver `0x597210` hands
  entries 0 to 3 of the vector to `0x5974f0` (call at `0x5974b0`): the generated coverage and three images
  ([how the vector is built](ec_original_water_code.md#terrain-coverage-is-generated-from-neighboring-material-ownership)).
  The loader `0x461800` appends the coverage first (`0x461901` to `0x461909`), then the authored images (loop from
  `0x461920`). A fourth image is ordinary art. Read as a normal map, it turned the blue floor (material 89) and sixteen
  swamp variants (129 to 144) into normals.
- **Snow** alone has bump inputs (factory `0x4616e0`, constructor `0x4600f0`), and they are no normal map either: its item 3
  is a luminance bump (du/dv) that moves item 4, the environment map, added over the lit colour (Draw `0x00597f00`, traced
  2026-11-27; `sample_ec_bump_environment` in `land/sampling.wesl`). Materials that bind both carry
  `LAND_PAGE_LOOKUP_FLAG_BUMP_ENVIRONMENT`, so the others do not read those roles per pixel.
- **Land Bump Maps** derives its bumps from each texture's own light and dark texels, snow included; it reads no shipped map.
- `TexLandEcPackage::resolve_material_render_layers()` gives the effective roles, with explicit normal overrides;
  `resolve_material_layer_slot()` gives the raw image.

To list authored images beside effective roles and slots (it refuses to overwrite its output; `--overrides` tries a
candidate table instead of the embedded one):

```sh
cargo run -p udd-conv-cli --example inspect_ec_land_layers -- \
  --package /path/to/tex_land_ec.uddp \
  --overrides dynamapper/assets/cc_ec_convtables/EcTerrainOverrides.kdl \
  --output <new file>.json
```

A present slot does not prove that a visible fragment samples it. Before raising an effect's strength because one place
does not react, try a place that has a receiver: grime needs a border between materials, projected shadows a caster, and
the colour wash is wider than a small view. KR Transition Grime has its own switch and does not depend on Grunge; it leaves flat Classic water and Enhanced liquids
alone.
