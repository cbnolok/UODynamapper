# uop-dict-populator-gui

A UOP package does not store the names of its files, only a hash of each name. `uop-dict-populator-gui` finds names by
trying patterns, and saves them in a **dictionary**: a `.dic` file that maps hashes to names. Mythic Package Editor and
[`uocf-editor-gui`](../uocf-editor-gui/README.md) use the same file to show names.

## Find names

1. **UOP Directory**: choose the folder with the `.uop` packages.
2. **Dictionary File**: choose the `.dic` file to extend, or a new one. Names already in it are kept. Hashes it lists
   without a name are not tried. The tools package has a large one in `shared/Dictionary.dic`; extend a copy of it.
3. **Configuration (TOML)**: write the patterns to try, as below.
4. Press **Start Cracking**. The log shows the names found.

The dictionary file is saved when the search ends, and also when you press **Stop**.

## Configuration

```toml
["Texture.uop"]
candidates = ["build/worldart/{:08}.dds"]
range = [0, 10000]

["LegacyTexture.uop"]
candidates = ["build/tileartlegacy/{:08}.dds"]
```

- Each section is a package. The quotes around its name are required, because the name has a dot. The sample text in the
  window lacks them: add them before you start. A package that is not in the folder is skipped.
- `candidates` lists the patterns. A pattern without a placeholder is tried once, as it is.
- `range` gives the first and the last number to try. Without it, every number the placeholder can show is tried.

| Placeholder | Writes 42 as | Numbers without `range` |
|---|---|---|
| `{:d}` | `42` | 0 to 1,000,000 |
| `{:04}` | `0042` | 0 to 9,999 |
| `{:05}` | `00042` | 0 to 99,999 |
| `{:06}` | `000042` | 0 to 999,999 |
| `{:07}` | `0000042` | 0 to 9,999,999 |
| `{:08}` | `00000042` | 0 to 99,999,999 |

All the placeholders of one pattern take the same number.

## Command line

[`uoppackage-cli populate-dict`](../uoppackage-cli/README.md#find-names) does the same search with the same
configuration file.
