# uocf-devtools-cli

Research commands for people who work on `uocf` and the converters. They read original client files and write evidence:
tables, KDL files and pictures. They are not part of the release packages.

Build and run them from the workspace, with the `dev-tool-tests` feature:

```
cargo run -p uocf-devtools-cli --features dev-tool-tests -- <command> --help
```

| Command | What it writes |
|---|---|
| `facet-evidence` | A KDL file of which terrain each Classic land id becomes in an Enhanced Client or Kingdom Reborn facet |
| `kr-ec-terrain-diff` | A CSV that compares two files of `facet-evidence`, one of Kingdom Reborn and one of the Enhanced Client |
| `kr-land-map` | `mappings.bin`, `observations.csv` and `sources.csv`: the Classic to Kingdom Reborn land table that `uocf` embeds, read from facets 0 to 4. See [KR land mappings](../../lib/uocf/assets/kr/README.md) |
| `texture-scanner` | A CSV of the DDS files in a folder: size, squareness, opacity |

The examples run without the feature:

| `cargo run -p uocf-devtools-cli --example ...` | What it does |
|---|---|
| `ec_research -- --client <folder> materials` | Prints the terrain materials; without ids, the liquid ones. `items` prints the shader blocks of the item ids you give, or a `--summary`, and `images` exports textures |
| `inspect_ec_hues -- --archive <Hues.uop> --output <folder> <ids>` | Prints and exports hue images |
| `inspect_ec_texture_extents -- --client <folder> <ids>` | Prints the size of each texture, or that it is missing |
