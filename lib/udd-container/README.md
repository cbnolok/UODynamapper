# udd-container

Reads and writes `.uddp` packages: many compressed entries in one file, found by id or by path. The crate knows nothing about Ultima Online. What the packages hold is the business of [`udd-assets`](../udd-assets/README.md).

The byte layout is in [UDDP formats](../../docs/dev_wiki/UDDP_FORMATS.md#the-container).

```rust
use udd_container::{xxh64_virtual_path, UddpReader};

let package = UddpReader::load("tilemeta.uddp")?;
let bytes = package.read_file_by_path_hash(xxh64_virtual_path("path/of/an/entry.bin"))?;
```

| Part | What it does |
|---|---|
| `UddpReader` | Opens a package with a memory map (`load`), in memory (`load_in_memory`) or from bytes (`open`). Lists and decodes its entries. `open_section` reads a package stored inside another one, without a copy. |
| `UddpReaderOptions` | Turns the cache of decoded entries on |
| `UddpBuilder` | Builds a package in memory. `write_with_entries` writes a copy of a package with some entries replaced or added. |
| `UddpStreamingBuilder` | Builds a large package: compressed entries wait in a file beside the output, not in memory |
| `CompressionFlag` | How to compress an entry: a fixed codec, or a rule that picks one. `Codec` is what the entry then says. |
| `bc7_fields` | Splits BC7 blocks by field so that they pack better. `FieldsPage` keeps a page split and joins only the rectangle you ask for. |
| `UddpiBuilder`, `UddpiApplier` | Make and apply a patch package (`.uddpi`) |
| `set_parallel_executor` | Chooses the threads that decode large entries. The default is a pool of up to 8 threads. |
| `uddf` | A wrapper for one payload in a file of its own. Nothing in the workspace uses it. |

- A builder writes beside the output and moves the finished file over it, so a failure leaves the old package as it was.
- A package with an unknown version or codec, or with a reserved bit set, does not open.
