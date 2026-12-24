# gamebryo-nif

Reads and writes Gamebryo NIF files, the 3D scene format of the Enhanced and Kingdom Reborn clients' effects. The crate is generic Gamebryo, with nothing specific to Ultima Online, and has no dependencies.

A file that is read and written back without changes keeps every byte. The tests check this on every NIF in the `EffectTexture.uop` of both clients.

The block, struct and enum types are generated from our own schema ([`codegen/schema/`](codegen/schema)), written from the stream loading code (`LoadBinary`) of the Gamebryo 2.6 SDK. Field names are the SDK member names in snake_case (`m_kPropertyList` is `property_list`).

## Supported files

- **Version**: 20.0.0.4, user version 0, little-endian. Any other version is refused.
- **Block types**: the 73 types in [`codegen/allowlist.txt`](codegen/allowlist.txt), which are the ones the client effects use and the other lights: nodes, geometry, properties, interpolators and controllers, and the `NiPSys*` particle systems. A block of any other type fails with `ErrorKind::UnknownBlockType`.
- **Not supported**: big-endian files, and versions with block size tables or string tables.

## API

```rust
use gamebryo_nif::{Block, KeyType, NiFloatData, NiNode, NiSourceTexture, NifFile};

let mut nif = NifFile::read(&bytes)?;           // header, blocks: Vec<Block>, roots
for (index, node) in nif.blocks_of::<NiNode>() { // NiNode and subtypes (NiBillboardNode, ...)
    // Objects embed their parent as `base` and Deref to it: `node.name` is NiObjectNET's field.
    for child in &node.children {                // Vec<Ref<NiAVObject>>
        let _child = nif.get(*child);            // Option<&NiAVObject>, type-checked
    }
}
if let Some(texture) = nif.blocks[3].get_mut::<NiSourceTexture>() {
    texture.filename.set("textures/fx.dds");
}
let mut data = NiFloatData::default();           // defaults are the SDK constructors' values
data.key_type = KeyType::BEZKEY;                 // keys: Vec<NiKey<f32>>, num_keys: u32
nif.blocks.push(Block::from(data));
let bytes = nif.write()?;                        // Result: array lengths are checked
```

- `Block` is an enum with one variant per block type. `BlockType` lists the type names and their ancestry.
- `Ref<T>` and `Ptr<T>` are typed block indices; `-1` is none. `NifFile::link_issues()` lists links to a missing block or to a block of the wrong type. `read_checked` reads a file and refuses it when it has such a link.
- Enums, bitflags and bitfields are newtypes over the stored integer, with named constants. A value the SDK does not name is kept as it is.
- Strings are `NifString` (raw bytes). `NiBool` is one raw byte, because files store values other than 0 and 1.
- Names that are Rust keywords are raw identifiers (`r#static`, `r#type`, `r#ref`).
- An error carries the byte offset, the block and the field path:
  `block 12 (NiNode), field rotate.m01, offset 0x7c: unexpected end of data (need 4 bytes, 1 left)`.

### Lengths and conditions

- Lists that the SDK stores with their own count in front are written with their current length.
- Other lists take their length from other fields, such as `vertices` or `num_keys`. After you resize one, update those fields, or `write()` reports `LengthMismatch` with the field path.
- A conditional field always exists in the Rust struct. While its condition is false it is not read or written. Turning on the field that controls it (for example `has_texture_transform`) brings it back.
- Values the SDK fixes up after reading, such as deprecated apply modes, are kept as stored.

### Reflection, for editors

`Block::fields()` and `fields_mut()` (from the `Reflect` trait, on every block and struct) list the fields in file order, so a property grid can show and edit every block type without code for each. A field has:

- `info`: the schema name, the type, the type that declares it, the length expression and the text of the condition;
- `present`: whether its condition holds now;
- `value`: a typed view: an integer, `F32`, `Bool`, `String`, `Enum` (with its options or bitfield members), `Link`, `Struct` (nested fields) or `List` (with insert, duplicate and remove).

A list with its own count in front has no `info.length`.

## Layout

```
codegen/
  generate.py        generator (Python 3.9+ standard library only); its docstring describes the schema format
  allowlist.txt      block types to generate (ancestors, structs and enums follow)
  schema/            the stream layout of each class
    basic.schema       math types (NiPoint3, NiMatrix3, NiColorA, NiQuatTransform, ...)
    nimain.schema      scene graph, properties, extra data, effects, textures, geometry
    nianimation.schema interpolator controllers, interpolators, keys, key data
    niparticle.schema  particle systems, modifiers, emitters, controllers
src/
  lib.rs             crate docs, re-exports, the enum trait macro
  file.rs            NifFile, header and footer (written by hand for 20.0.0.4), link checks
  io.rs              Reader/Writer, the NifIo trait, field and array helpers
  types.rs           NifString, NiBool, Ref/Ptr, NiObjectType
  reflect.rs         Reflect, Field/FieldInfo, Value/ValueMut, NifEnum
  error.rs           NifError with offset, block and field path
  generated/         @generated: enums.rs, compounds.rs, objects.rs, blocks.rs, mod.rs
  tests.rs           unit tests on synthetic files
tests/real_files.rs  ignored tests: round trip of real files
```

## The schema

Each class is described the way its `LoadBinary` reads it, with the SDK source cited:

```
# m_kEffectList is a NiTPointerList<NiDynamicEffect*>: the node does not own its effects.
object NiNode : NiAVObject from "CoreLibs/NiMain/NiNode.cpp"
    children: Ref<NiAVObject>[u32]
    effect_list: Ptr<NiDynamicEffect>[u32]
```

- A value read into a local takes the local's name (`NiBool bHasMap` is `has_map`). Defaults are the values the SDK constructors set.
- `Ref<T>` is a link the object owns, `Ptr<T>` one it does not. `T[u32]` is a list with its count in front.
- Version checks (`NiStream::GetVersion(...)`) become `since` and `before` gates. The schema covers versions from 10.1.0.114, the oldest the SDK loads, up to but not including 20.1.0.1, where strings move to a table.
- Where the SDK reads in a loop or through a table of key classes, the schema spells the result out:
  - `NiTexturingProperty` reads `map_count` map slots. The schema has one field per slot up to the bump map, then a list of the remaining slots (the decal maps).
  - Key arrays are `NiKey<T>` (`time`, `value`, the Bezier tangents and the TCB parameters, each present for its key type) and `NiRotKey`. The data block passes its key type as `arg`. Euler rotation keys (`NiEulerRotKey`) hold three float key lists.
  - `NiGeometryData` stores three normal arrays in `normal` when `data_flags` has an NBT method, and the texture coordinate sets as rows of `vertices` entries.
- `NiPixelFormat` is a struct inside `NiPixelData`, not a block.
- Objects that are only link targets (such as `NiCollisionObject` and `NiSkinInstance`) are declared `extern`. They become marker types, and a block of their type cannot be read.
- `NiExtraData`, `NiParticles` and `NiParticlesData` are generated as parents only. Add them to the allowlist if a file uses them as blocks.

## Regenerating

```sh
python3 -I lib/ec-effects/gamebryo-nif/codegen/generate.py
```

The defaults reproduce the checked-in `src/generated/` byte for byte. The options are `--version`, `--user-version`, `--schema`, `--allowlist` and `--out`.

- The generator resolves every version gate, so the structs hold exactly the fields that version stores.
- Conditions, array lengths and `arg` values become Rust expressions over the struct's fields. A field that is not stored evaluates to its default.
- A field declared more than once under one name is one Rust field.
- Generic structs (`NiKey<T>`) become Rust generics. Structs with a parent embed it as `base`, like objects.
- Jagged arrays, nested generic arguments and unknown names in expressions stop it with an error.

**To add a block type**: describe it in the schema from the SDK's `LoadBinary`, add it to `allowlist.txt`, regenerate, and extend the tests.

**To add a version**: generate it into its own module (`--out`). The header in `file.rs` and the module `lib.rs` re-exports would then have to depend on the version.

## Tests

```sh
cargo test -p gamebryo-nif

# Every NIF of the real clients
UO_EC_CLIENT_DIR=/path/to/enhanced/client UO_KR_CLIENT_DIR=/path/to/kr/client \
  cargo test -p gamebryo-nif --test real_files -- --ignored --nocapture
```

The real-file tests check the byte-exact round trip and the links, and compare the number of files and blocks with those of the known packages. Set `GAMEBRYO_NIF_DIR` instead of `UO_EC_CLIENT_DIR` to test a folder of extracted files.

## License

Apache-2.0, like the repository. The schema is our own description of the stream format, derived from the SDK's stream loading code; it contains no third-party format description. The generated code contains only what the schema states.
