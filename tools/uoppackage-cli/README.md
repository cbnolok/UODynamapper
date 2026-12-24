# uoppackage-cli

`uoppackage-cli` works on `.uop` packages as containers: it unpacks them, puts a file back, and finds the names of
their entries. A UOP package does not store file names, only a hash of each name. A **dictionary** (`.dic`) maps the
hashes back to names.

It does not look at what an entry contains. To replace a texture, a string table or an animation with checks for its
format, use [`uocf-cli`](../uocf-cli/README.md).

| Task | Command |
|---|---|
| Unpack a package into a folder | `extract <package> <folder>` |
| Replace one entry | `replace <package> <hash> <file> -o <copy>` |
| Recompress a package and remove its gaps | `rebuild <package> -o <copy>` |
| Hash a name | `hash <name>` |
| Find the name behind a hash, by trying every combination | `crack <hash>` |
| Find names from patterns such as `build/worldart/{:08}.dds` | `populate-dict -c <config> -u <folder>` |
| Join dictionaries | `merge-dic -o <result> <file>...` |

`uoppackage-cli <command> --help` lists every option.

## Unpack and replace

```
uoppackage-cli extract Texture.uop textures
uoppackage-cli replace Texture.uop 0x<hash> new.dds -o Texture_new.uop
```

An entry whose name is known is written under its name. The others are written as `0x<hash>.dds`, `.png`, `.bmp` or
`.dat`, so the hash to give to `replace` is in the file name. `extract` knows the names of the item art; for more, pass
the client's `string_dictionary.uop` with `--dictionary`. That option does not take a `.dic` file.

`replace` and `rebuild` never write over the source package.

The official patcher downloads edited entries again and deletes added ones. Keep edited packages in a copy of the client
that the patcher never runs on.

## Find names

If you know most of a name, `crack` tries the missing part:

```
uoppackage-cli hash build/worldart/00000005.dds
uoppackage-cli crack 0x<hash> --prefix build/worldart/0000000 --suffix .dds --max-len 1
```

It tries lower case letters and digits, up to 8 of them. Each extra character multiplies the time by 36, so narrow the
search with `--charset`, `--min-len` and `--max-len`.

For names that follow a pattern with a number, `populate-dict` is much faster. It reads the packages that a
configuration file names, tries the patterns on the hashes that are not in the dictionary, and saves the names it finds.
A hash that the dictionary lists without a name is not tried.

```
uoppackage-cli populate-dict -c patterns.toml -u <client folder> -i Dictionary.dic -o Dictionary_new.dic
```

The configuration file is the one of the graphical tool, described in
[its guide](../uop-dict-populator-gui/README.md#configuration).
