# effect-player

What the entries of `effects_ec.uddp` play, prepared for a renderer. The crate has no engine, GPU or GUI in it. It reads
the package through `udd-assets`, and how an effect looks is decided by [`particle-sim`](../particle-sim/README.md).
Dynamapper draws what comes out of it: [Particle effects](../../../docs/dev_wiki/rendering/PARTICLE_EFFECTS.md).

## Modules

- **`resolve`**: which particle systems an entry plays. An entry is a list of definition nodes: particles, things that
  are not drawn, and choices among children (by the object's hue, the detail level, at random, in turns). `walk`
  reports every node that one play reaches and the choice it makes. `resolve` keeps the particles that can be drawn,
  each with the key of its simulation (`VariantKey`) and its place. `hue_cases` lists the hues that change what is
  played. The effect inspector shows what `walk` reports.
- **`variant`**: the simulations of a `VariantKey`. The copies of a placed effect share up to eight, or a single one
  when nothing in the effect is random (`LoopingVariant`). They never end. The first is seven seconds old when it is
  first shown, and each further one a part of its cycle older, so that they do not all do the same at once. A copy takes
  its own by its cell (`seed_of_cell`). Each is stepped by itself, so one that nobody sees costs nothing. An effect that
  is played starts one of its own (`OneShot`).
- **`clock`**: turns the times of frames into the simulations' updates, whole milliseconds and at most 33 of them.
- **`flatten`**: turns the frames of the simulations into one list of vertices and triangles, records of the textures
  and the pixel formula they are drawn with (`EffectState`), and runs of equal blending in the client's draw order. Three
  of the five blendings (`EffectBlend`) serve the effects of the package; `Subtract` and `ReverseSubtract` are there for
  the render modes of the Classic client's frames, which a renderer can draw with the same records.
- **`textures`**: the package's textures as the layers of six texture arrays, which a renderer binds once.
  `TextureWord` packs where a texture lies and how it is addressed into one `u32` for the shader.
- **`test_package`** (feature `test-package`): a small synthetic package for the tests of the crates that use this one.

## The texture layers

- A layer is square. A smaller texture fills it by repeating, so wrapping works in hardware and the shader only divides
  the coordinates by the number of repeats. The stored blocks are copied, not decoded.
- Clamping is the shader's work: before the division it clamps the coordinate to half a texel within 0..1, the texel
  being that of the sampled mip level. A blend of two levels takes a coordinate and a sample for each
  (`TextureWord::addressed`).
- A texture that repeats has no levels below one block (4x4 texels for the BC formats): two copies cannot share a
  block. The word holds the last level there is. A texture that is itself narrower than a block is an error.
- Plain pixels whose size does not divide a layer (125x125 and 129x128 in the client) are resampled to the layer with
  the simulator's sampler. A BC texture that does not divide its layer is an error that names it.
- A texture without pixels in the package has no word. The client draws it white (`TextureWord::WHITE`).
- A word can also name a picture that the renderer keeps in a buffer of its own (`TextureWord::picture`): the frames of
  the Classic client.

## From a simulation to triangles

- Placing, lighting and texture coordinates are particle-sim's own functions (`expand_sprite`, `mesh_vertices`), and
  the order is its `RenderFrame::draw_order`. A renderer samples the textures, combines them as `combine_textures`
  does, puts out what `EffectOutput` says and blends by `EffectBlend`.
- Positions are right and up from the anchor, up in the renderer's height (`EFFECT_UNIT_WORLD_Y`). Of the depth along
  the client's view two things are kept: how many rows of cells a vertex lies nearer than the anchor
  (`EffectVertex::rows_nearer`), by which a shader can tell what has sunk into the ground, and the mean depth of all that
  one simulation drew (`FlatSpan::depth`), which orders the parts of an effect that has several.
- Hidden faces are left out here, so the renderer draws both. The client's depth buffer is not used.
- Everything is drawn, however near or far. The client's camera has a near plane 1.87 units before an effect in the
  middle of its screen, and what lies before it is lost there: the jets of the fountains, half of a poison field, some
  sparkles. That is a fault, and not copied (`FlatFrame::append`).
- One blend is only approximated: `InvDestColor/InvSrcAlpha`, which `lich_howl.nif` alone has.

## Tests

`cargo test -p effect-player` needs no files. The ignored tests in `tests/real_package.rs` read the installed package
and need the feature `test-package` (the command is in the file): they decode every layer and compare it with its
texture, resolve every entry with every hue the cases name, play every variant to its end or for a minute, and compare
the pictures of the flat frames with those of particle-sim's rasterizer. The feature also gives the tests of other
crates those pictures (`test_pictures`) and a small package (`test_package`).
