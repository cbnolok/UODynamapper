# effect-player

What the entries of `effects_ec.uddp` play, prepared for a renderer. The crate has no engine, GPU or GUI in it. It reads
the package through `udd-assets`, and how an effect looks is decided by [`particle-sim`](../particle-sim/README.md).

## Modules

- **`resolve`**: which particle systems an entry plays. An entry is a list of definition nodes: particles, things that
  are not drawn, and choices among children (by the object's hue, the detail level, at random, in turns). `walk`
  reports every node that one play reaches and the choice it makes. `resolve` keeps the particles that can be drawn,
  each with the key of its simulation (`VariantKey`) and its place. The effect inspector shows what `walk` reports.
- **`textures`**: the package's textures as the layers of six texture arrays, which a renderer binds once.
  `TextureWord` packs where a texture lies and how it is addressed into one `u32` for the shader.
- **`test_package`** (feature `test-package`): a small synthetic package for the tests of the crates that use this one.

## The texture layers

- A layer is square. A smaller texture fills it by repeating, so wrapping works in hardware and the shader only divides
  the coordinates by the number of repeats. The stored blocks are copied, not decoded.
- A texture that repeats has no levels below one block (4x4 texels for the BC formats): two copies cannot share a
  block. The word holds the last level there is.
- Plain pixels whose size does not divide a layer (125x125 and 129x128 in the client) are resampled to the layer with
  the simulator's sampler. A BC texture that does not divide its layer is an error that names it.
- A texture without pixels in the package has no word. The client draws it white (`TextureWord::WHITE`).

## Tests

`cargo test -p effect-player` needs no files. The ignored tests in `tests/real_package.rs` read the installed package:
they decode every layer and compare it with its texture, and resolve every entry with every hue the cases name.
