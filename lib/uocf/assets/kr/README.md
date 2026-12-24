# Kingdom Reborn data

Kingdom Reborn data that ships with the project, so that nobody needs the old client.

| File | What it is |
|---|---|
| `mappings.bin` | Classic to KR land routes, counted in the shipped KR facets |
| `mappings_unverified.bin` | More routes, for ids those facets do not use. Not verified. |
| `observations.csv` | Every `(classic_land, material, subtype)` seen in the facets, with its number of squares |
| `sources.csv`, `sources.sha256` | The facets the routes come from: size, sectors, squares, checksums |
| `kr_delta.uddp` | The KR client files the packers read, as a difference from the Enhanced Client |

The two `.bin` files are embedded in `uocf`. What the routes mean, how far to trust them and their file format are in [KR_FACET_MAPPINGS.md](../../src/kr/facet/KR_FACET_MAPPINGS.md).

## Regenerate the land routes

From the repository root, with a KR client that has facets 0 to 4:

```sh
cargo run -p uocf-devtools-cli --features dev-tool-tests -- kr-land-map \
  --client-dir '/path/to/UO - Old KR' \
  --output-dir lib/uocf/assets/kr --verify-shipped
```

- It writes `mappings.bin`, `observations.csv` and `sources.csv`. The same facets always give the same files.
- `--verify-shipped` fails when the routes differ from the bundled ones. Leave it out only to look at another client.
- It never touches `mappings_unverified.bin`. Refresh `sources.sha256` by hand if you change the source client.

## The KR delta

`kr_delta.uddp` rebuilds six files from an Enhanced Client: `tileart.uop`, `string_dictionary.uop`, `TerrainDefinition.uop`, `Texture.uop`, `TerrainTexture.uop` and `SystemTextures.uop`. The packers use it to add the Kingdom Reborn data to the Enhanced packages. It holds no facets.

- The first three files are rebuilt byte for byte.
- A texture that KR shares with the Enhanced Client is not stored. Neither is one that KR only compressed again: the Enhanced texture takes its place, so those files are not byte for byte.
- Every other texture is stored whole.

The rebuild checks each entry by its hash. With another Enhanced Client than the one the delta was made from, some textures can differ: the rebuild uses them and lists them in one warning.

To make it again, from the repository root:

```sh
cargo run --release -p udd-conv-cli --bin udd-cli -- pack make-kr-delta \
  --krdir '/path/to/UO - Old KR' --ecdir '/path/to/Ultima Online Enhanced' \
  --output lib/uocf/assets/kr/kr_delta.uddp
```

The command checks the rebuild before it writes the file. The ignored `kr_delta_client` test of `udd-conv` checks the shipped file against the clients under `UO_CLIENT_ROOTS`. The layout is in [UDDP_FORMATS.md](../../../../docs/dev_wiki/UDDP_FORMATS.md#11-kr_deltauddp).
