# Particle Effects

The Enhanced Client draws fires, waterfalls, moongates, smoke and most spells as particle effects: sprites and small
meshes that move, fade and add their light to the picture. Dynamapper plays the same effects over its world view, from
the package `effects_ec.uddp`. This page tells what is drawn and when, how it gets into the frame, and what it costs.

Other pages hold what this one builds on:

- how an effect moves and looks: [`particle-sim`](../../../lib/ec-effects/particle-sim/README.md), the simulator, with
  its known differences from the client;
- which particle systems an entry of the package plays, the simulations that copies share, and their triangles:
  [`effect-player`](../../../lib/ec-effects/effect-player/README.md);
- the package: [`udd-assets`](../../../lib/udd-assets/README.md), section `effects_ec.uddp`;
- which items play an effect in which style, and the liquid under them: [Render style rules](STYLE_RULES.md), sections 1
  and 8;
- the commands that play one from outside:
  [the control channel](../../agent_notes/renderer_control_channel.md#requested-effects).

Code: `dynamapper/src/render/effects/` and `dynamapper/assets/shaders/world/effects/particle_effects.wesl` with
`particle_combine.wesl`. File names below without a folder are in the first.

## What is drawn, and when

There are three kinds of effects, drawn by the same pass:

- **Effects of items.** A static of the map, or a placed item, whose tile record names an effect plays it for as long as
  it stands there. Only effects that never end are played so: 250 items have one; they play 169
  different variants of effects (`items.rs`), each with up to 8 simulations.
- **Requested effects.** One effect that is asked for, as a server does for a spell or an explosion: on a mobile, on a
  cell, in flight from one to the other, or a lightning (`requests.rs`). It has a start and an end.
- **Placed effects.** The `effects` rows of a [scene file](../../scene_files.md) and what `place_effect` places. They
  play as requested effects do, again and again, while they are near the view (`mirror.rs`).

The Classic art shows frames: pictures that follow each other. The styles with Enhanced art draw what two settings of
`world_rendering.toml` and of the Options dialog say:

- `effect_display` ("Show Effects As"): `frames`, the default; `particles`, where an effect without particles still
  shows its frames, and an arrow in flight its frames and its trail; `both`, the particles over the frames.
- `effect_frames` ("Effect Frames"), which pictures those frames are: `enhanced`, the default, the painted ones of the
  Enhanced Client where it has them, else the Classic ones; `classic`, always the Classic ones.

`EffectStyle::new` puts the art and the two settings together, and `EffectDisplay` alone says what a value shows.

### What shows for an item

| The item | `frames` | `particles` | `both` |
|---|---|---|---|
| shown by an effect alone (fires, falls, fields, moongates) | its frames | its effect | its effect over its frames |
| with an effect beside its picture (braziers, torches, fountains) | its picture | its picture and its effect | the same |
| whose effect ends, shows nothing, or lacks the item's hue | its frames | its frames | its frames |

With `effect_frames` on `classic`, an item whose upright Enhanced picture is animated beside its effect has the Classic
picture under `frames` and `both`, so that no painted flame burns beside Classic fires. A still picture beside an effect
(rocks, crystals) and a surface (swamp, lava) stay Enhanced. The code is `effect_picture` and `static_visual_kind` in
`render/statics/static_source.rs`.

### What shows for a request

A request names an `effect`, the animated item whose frames play, and a `parteffect`, the particle effect by its
number in the packets; either may be missing. The same two words stand in `Spells.kdl`, on the control channel and in
the Effects window. "Own particles" are those that the record of the item names:

| The request | `frames` | `particles` | `both` |
|---|---|---|---|
| in one place, an effect with own particles | frames | own particles | both |
| in one place, an effect without | frames | frames | frames |
| in one place, an effect and a particle effect | frames | the particle effect | both |
| in one place, a particle effect that the package lacks | frames | frames | frames |
| in one place, particle effect 9501 ("nothing") | frames | nothing | frames |
| in one place, particle effect 9502 ("the item alone") | frames | frames | frames |
| in one place, a particle effect alone | the particle effect | the particle effect | the particle effect |
| in one place, alone, one that the package lacks, 9501 or 9502 | nothing | nothing | nothing |
| in flight, an effect with own particles | frames | own particles | both |
| in flight, an effect whose own particles are only a trail (arrow, bolt) | frames | both | both |
| in flight, an effect without, or with particle effect 9502 | frames | frames | frames |
| in flight, no effect | nothing | nothing | nothing |
| a lightning | the Classic client's gumps | particle effect 667 | both |
| the explosion after a flight (9502 counts as 9501) | frames | as in one place | as in one place |

Particles that nobody would see count as none, so the frames show in their place (`EffectPackage::draws`): of an effect
without a case for the hue, of one that never draws anything, and of one that begins only after the flight or the
`duration` is over. To know it, each effect is tried out once, for up to 7 seconds of its own time. Two pieces of the
lava falls have no effect of their own and play that of their neighbour, as the placed items do (`LAVA_WITHOUT_EFFECT`).

Particles are only a trail (`EffectPackage::draws_only_a_trail`) when they draw something in flight and nothing where
they stand, and none of them has attach mode 2, which marks the flying item itself. Of the client's items these are the
arrow (0x0F42), the bolt (0x1BFE) and Cupid's arrow (0x4F7A), which share the script `arrow.ems`: a streak one or two
pixels thin, with the shaft and the tip of an arrow on it, and in the Enhanced Client nothing else. Dynamapper draws
the frames too, as with `both`, turned to the flight and hued; the streak runs ahead of them. The eagle of Eagle
Strike (0x407A) draws only in flight as well, but has attach mode 2 and is a whole eagle: its particles show alone.

One case stays poor with `particles`: without a `duration` the particles of an item that does not animate are stopped
after one tick. A few effects, such as the glow of the soulstones, have shown nothing by then.

A flight never plays the particle effect it is sent with, as in the Enhanced Client. Without the package every request
shows its frames, and so does Classic art, which has nothing for a request without an effect. The code is
`resolve_request` in `dynamapper/src/world/effect_request.rs`.

### In every case

An item shows its frames until the package is loaded and the pass can draw. No item's effect is drawn from
`RADAR_DOT_MIN_ZOOM` (20) on, where statics are dots. Map exports show the frames.

## From an item to a triangle

1. **Load** (`load.rs`). The package is read by a background job when an effect is first wanted. With `effect_display`
   on `frames` it is read only for a particle effect that comes without an effect. Its 239 textures (7.7 MB) go into
   six texture arrays (`textures.rs`), so that no draw has to be split by texture. A second job readies the effects of
   the items: it runs each for at least 7 seconds of its own time (`WARM_UP_MS`), so that no fountain starts empty.
   That takes about a second.
2. **Anchors** (`emit_effect_anchor` in `render/statics/statics_collect.rs`). When a chunk of statics is built, each
   item that plays an effect leaves an anchor: its place, its draw order, its cave flags. So whatever hides the static,
   such as a floor cut away or a cave, hides its effect without a rule of its own.
3. **Simulations** (`world.rs`). Copies of an effect share up to 8 simulations (`MAX_SEEDS_PER_VARIANT`), or a single
   one if nothing in it is random. The cell picks which, so an item always shows the same one. Only the simulations
   that a copy in view shows are stepped, each once a frame. A requested effect has a simulation of its own.
4. **Triangles.** `effect-player` turns each simulation into triangles, once, whatever the number of its copies. The
   copies are sorted from the farthest to the nearest (`lay_out`), and the finished `EffectFrame` goes to the render
   world (`frame.rs`).
5. **The pass** (`pass.rs`) draws them.

An effect stands in the plane in which upright art of its cell stands, not at the corner of the cell where the client
places it (`CELL_TO_UPRIGHT_PLANE`). To the camera that follows the player the two look the same. In a turned or a
perspective camera, a flame at that corner would stand beside its brazier.

## The pass and its layer

The pass runs after tonemapping and before the fog. The client blends on the 8-bit values of its picture. Our frame is
an sRGB texture, which the GPU blends in linear light, and a field of fire looks plainly different there. So the pass
does not draw into the frame:

1. it copies the part of the frame that the effects touch into a layer that holds the same bytes but is not sRGB
   (`Rgba8Unorm`);
2. it draws all effects there;
3. it copies the part back. Pixels that no effect touches keep their bytes.

What follows from this place in the frame:

- the fog lies over the effects, and the night darkens them, as the clients' night does;
- grading, grunge and the tone of a style do not change them;
- the frame's alpha is not written: the KR-like style keeps its shadows there, and they fall on the effects too;
- both cameras of the window need `COPY_DST` among the uses of their picture (`shared_main_texture_usages` in
  `render/view/camera.rs`). With different uses Bevy gives each camera a picture of its own, and the interface would
  stand over nothing;
- a frame of another format than `Rgba8UnormSrgb` gets no effects, and the log says so once.

Outside the player's cave the ground is darkened, and light added on top of it would pile up to white. There an effect
covers the ground as much as it is bright instead of adding to it, and takes the darker tone (`cave_outside_cover`).

## Blending

The effects of the client use a dozen pairs of blend factors, and the Classic client's frames have render modes. All of
them are drawn with five blendings, chosen by `EffectBlend`, and a formula for what the shader puts out,
`EffectOutput` (both in `effect-player/src/flatten.rs`). `out` is the shader's output, `d` the picture so far:

| Blending | Result | Used for |
|---|---|---|
| Over | `out.rgb + d (1 - out.a)` | everything that covers or adds light; with `out.a` = 0 it only adds |
| Multiply | `d out` | what darkens the picture; Classic render modes 1 and 8 to 15 |
| Screen | `out + d (1 - out)` | light that adds less the brighter the picture is |
| Subtract | `out - d` | Classic render mode 7 |
| ReverseSubtract | `d - out` | Classic render mode 6 |

As covering and adding are one blending, an effect that mixes them needs no change of pipeline, and neighbours in the
draw order with one blending go to the GPU as one command. Two things are only near the clients: the blend of one mesh,
`lich_howl.nif`, and the Classic render modes 3 to 5, which lack their last term.

## What hides an effect

The pass has no depth buffer of its own and writes no depth. The shader compares each pixel with the depth of the frame
and leaves out what lies behind (`effect_view_z`). Dynamapper orders the world by rows of cells and height, not by
distance ([Depth scale](DEPTH_SCALE_AND_KR_CLIENT.md)), and an effect takes part in that order through the functions of
`art/depth.wesl` that order mobiles:

- **Over the height of the ground** an effect stands where its item stands: over the item and what else is in that cell
  at that height (`EFFECT_TIE_LEVEL`), behind what stands in the rows in front.
- **Under the height of the ground** each pixel lies on the ground of the cell it is seen over, as the feet of a mobile
  do. So a waterfall runs over the land before it, and a tree there still covers it. It fades out over three rows
  (`EFFECT_SINK_ROWS`), where the client cuts it off in a hard line.
- **Under a roof or an upper floor** the part of a requested effect that rises past it goes under what covers it.
- **In the player's cave** it is lifted over the map with the cave.

Blended surfaces write no depth, so they hide no effect. With MSAA the first sample of the depth counts, and the edge of
something in front of an effect is not smoothed.

## Time

Effects run on the time of the frames, in whole milliseconds and in steps of at most 33 ms (`EffectClock`). Of a longer
stall 100 ms are caught up and the rest is dropped.

`world_rendering.animate_static_items` off ("Animate Them" in the Preferences) holds the effects of the items still. An
app started with it off always shows them at the same moment, so that two captures are equal. A placed effect is then
held at half a second, or halfway when it is shorter or flies (`Hold::Still`); one whose particles begin later than
that, at most half a second after they begin. The particles of a long flight begin at most 7 seconds before the moment
it is held at. Requested effects have their own clock, which this setting does not stop. The control channel can hold
one at an age (`hold_secs`).

## Requested effects and spells

An `EffectRequest` (`dynamapper/src/world/effect_request.rs`) has the fields of the packets 0x70, 0xC0 and 0xC7, by
which a server asks for an effect; what the packets call the item is its `effect`, and their effect its `parteffect`.
Dynamapper reads no packets yet. Four things ask for effects today:

- the Effects window (**F5**), which plays spells, effects and particle effects;
- the control channel: `play_effect`, `cast_spell`, `clear_effects`, and `place_effect`;
- the scene files, with their `effects` rows;
- the fixtures of the visual harness and the plans of the scripted capture, through the control channel.

Good to know when working with them:

- The number of a particle effect is a packet's everywhere. The entry in the package is one lower: 5052 is entry 5051.
- `resolve_request` alone decides what a request shows, from its fields, the art and the settings.
- A duration counts ticks of 50 ms, for the frames and the particles alike. Without one the frames play once and the
  own particles as long; a particle effect that the request names ends by itself or, when it loops, plays until it is
  cleared.
- A flight is followed by its explosion, or by the flight back. What follows plays also when the target is gone.
- An effect on a mobile moves with it, and stops when the mobile goes.
- At most 64 play at once (`MAX_ACTIVE_EFFECTS`). For one more the oldest goes.
- The frames (`frames.rs`) are drawn by the same pass: hued, turned to the flight and blended by the request's render
  mode, each texel a sharp square. Which frames, their order and their time are the Classic client's. With
  `effect_frames` on `enhanced` their pictures are the painted ones when there is one for each frame: of what is thrown
  and shot (arrows, bolts, a rock, a sword, a hammer), of no spell. Half transparent texels stay so.
- The hue of a request is the one drawn, as every other hue here. The packets number it one lower, and so do
  `Spells.kdl` and `play_effect`, which take a packet's numbers.

### Placed effects

A placed effect is an object of the one store that also holds the placed items, multis, mobiles and lights
(`world/placed.rs`, `PlacedKind::Effect`). It has no tiles, and its change marks no block, so no chunk is built again
for it. `EffectRequest::of_placed` makes a request of it, and `mirror.rs` starts that request:

- **Which play:** those whose cell lies on the land chunks in view or on the ring of chunks around them, a flight by the
  cell it starts from; at most 64, the nearest to the middle of the view (`MAX_PLACED_EFFECTS`). They do not count
  among the 64 requested ones.
- **When they start:** at once, then at each `every`. A start that is not over plays on beside the next, but there are
  never more than four of one object (`MAX_STARTS_OF_ONE_ROW`), and none starts while the one before is still being
  loaded. Without `every` the next start comes when the last is over. When a setting or the style changes, the newest
  start alone begins anew.
- **When what loops ends** (`LoopEnd`): with a duration, after it; with `every`, the frames and an item's own particles
  after one pass of the frames, a looping particle effect when the next one starts; in the explosion after a flight,
  after one pass of its frames; else never.
- **When it is hidden:** with the floor that the view cuts away, if it stands there; a flight for as long as it is over
  that floor. The same goes for a request, unless it plays on a mobile, or flies from or to one: a mobile is drawn
  there too.
- **When they go:** at once, with the particles in the air, when the object is changed or removed, the view leaves it or
  the map changes. The others play on.

### Spells

No client file says what a spell looks like: the servers choose it. Ours are in a table,
`dynamapper/assets/runtime_specs/effects/Spells.kdl`, which is read at startup. Its comments explain the rows and where
the numbers come from.

## What it costs

Measured on 2026-12-31 on a laptop with a Radeon 880M, its CPU held at 2.0 GHz, at 1900x1000 in a release build. The
figures are ms a frame with `effect_display` on `particles` less those on `frames`, in Enhanced and UOD-Painterly.

| View | Copies | CPU, all threads | of it the main thread | The pass on the GPU | The whole frame |
|---|---:|---:|---:|---:|---:|
| waterfalls, zoom 1 (map 5 at 1190,2675) | 312 | 0.7 to 0.8 | 0.4 to 0.5 | 0.30 to 0.32 | 0.2 to 0.3 |
| the densest fires, zoom 1 (map 5 at 600,1850) | 39 | 0.5 to 0.6 | 0.3 | 0.07 | 0.2 |
| many kinds at once, zoom 5 (map 5 at 1111,1078) | 849 | 1.6 | 1.2 | 0.13 to 0.14 | 0.3 to 0.4 |
| open field without effects | 0 | none | none | none | none |

- With `frames` and nothing requested or placed near the view there is no cost: nothing is loaded, and the pass returns
  at once.
- One looping requested effect takes 0.1 ms of CPU, twenty 0.2 to 0.3 ms. Twenty Flame Strikes at once take 0.35 to
  0.46 ms of CPU and 0.32 ms of GPU.
- Forty effects of a scene file in view at zoom 1, of ten kinds, against the same place without them; here the CPU's
  clock was free, and other work took up to 3 of its 20 threads:

  | `effect_display` | CPU, all threads | of it the main thread | The pass on the GPU | The whole frame |
  |---|---:|---:|---:|---:|
  | `frames` | 0.8 to 0.9 | 0.4 to 0.5 | 0.07 to 0.08 | 0.2 |
  | `particles` | 0.9 to 1.1 | 0.7 to 0.9 | 0.15 to 0.16 | 0.35 |
  | `both` | 1.2 | 0.8 | 0.18 | 0.4 |

  That is the playing itself: forty rows of four kinds took what the same forty take as requests, to 0.05 ms of the
  main thread.
- The frame grows by more than the pass, as the two copies of the picture run outside it.
- The GPU meets its targets, 0.5 ms at zoom 1 and 1.0 ms at zoom 5. **The CPU does not meet its own**, 0.3 ms at zoom 1
  and 1.0 ms at zoom 5. A function profile, taken beside other work, puts about a third of the CPU time at zoom 5
  in making the triangles and about a fifth in stepping the simulations; at zoom 1 about half is the pass itself: its
  commands, copies and uploads.

Three things would take more off, none of them built: sprites that the GPU expands from one record each, which is a
second way through the shader; 4 simulations for each effect instead of 8, which changes the picture; and at most 60
steps a second, which gains only above 60 frames a second.

## What is left out

- The effects of mobiles and of their equipment.
- The hue of a thrown boomerang or glaive: these three systems alone take the hue of their object, and fly in their own
  colours here. Every other effect does so in the client too, or has a system of its own for a hue.
- The depth that a few meshes write among the parts of their own effect. At most 2.5% of such an effect's pixels change
  by it.
- The place of a spray behind its item: the systems named `..._downlong` are meant to go there and draw over it.
- Picking: the pointer goes through an effect, and where an item has no other picture, what lies under it answers.
- Sounds, screen fades and shakes.

## Checking a change

- `cargo test -p effect-player -p particle-sim` and `cargo test -p dynamapper effects`.
- The ignored tests of `render::effects` run the pass itself and need a Vulkan adapter and the installed packages:
  `UDD_PACKAGE_DIR=<folder> cargo test -p dynamapper render::effects -- --ignored`.
  `the_pass_draws_as_the_rasterizer` compares nearly every effect of the package with the simulator's own pictures.
- After a change of `Spells.kdl`: `cargo test -p dynamapper spells -- --include-ignored`, with `UDD_PACKAGE_DIR` too.
- The fixtures `effects-*` of the [visual harness](../../../skills/renderer-reference-validation/SKILL.md) hold every
  effect still. Those named `effects-requested-*` and `effects-classic-*` play requests.
- After a change of a shader: [`directx12-shader-check`](../../../skills/directx12-shader-check/SKILL.md).
