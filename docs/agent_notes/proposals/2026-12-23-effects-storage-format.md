# The storage format of the Enhanced Client's particle effects: keep it

Status: **decided: the format stays**. The study changed no code. The drawing it was made for has been built since
(2026-12-25 to 2026-12-31), in part differently from what sections 5.2 and 6 foresaw:
[Particle effects](../../dev_wiki/rendering/PARTICLE_EFFECTS.md) describes it as it is, and the notes at the start of
sections 5.2, 6, 7 and 8 say what took the place of their text.

Question (the user, 2026-12-23): "We can leave particle effects support for later, we have to understand if we'd better
change the format those are stored as." Answer to the proposal (the user, 2026-12-23): "i'd keep the format that's
easier to read and render by bevy. if keeping the current one is best, do that". Section 4.1 checks that against the
formats Bevy and its plugins read. Figures are **measured** unless marked *calculated*, *inferred* or *unknown*.

## 1. Answer

**Keep `effects_ec.uddp` as it is. No record, field or version changes, and no repack is needed to draw the effects.**

- It already holds what a renderer cannot work out: which tile plays which system and with what scale, offset,
  duration and loop flag; the compiled systems; the textures, ready for upload.
- What looked missing (extent on screen, warm-up time, sprite count, whether an effect draws nothing) comes
  out of one step the renderer needs anyway: running each effect for 7 simulated seconds before it is first shown, so
  that a fountain does not start empty. That takes 0.4 ms in the median and 11 ms at worst, in a background job.
- Storing those facts would not remove that step, and they would go wrong without a warning whenever the simulator is
  corrected (section 4, option B).
- No format that Bevy or a particle plugin reads by itself holds all effects: glTF none completely, the best plugin at
  most 59 of the 139 placed variants (section 4.1).
- The other formats considered solve a cost that is not there. The densest view at zoom 5 has 975 drawn effects and
  needs 0.3 to 0.4 ms of one thread per frame when copies of the same effect share simulations.

Section 7 names the three findings that would reopen the question, and one that could need a repack in this same format.

## 2. What the renderer needs, and where it comes from

| Need | Source | Stored today |
|---|---|---|
| Tile to systems, scale, offsets, duration, loop, attach mode | `tileart.bin`, `def_*.bin` | yes |
| Emitters, forces, curves, meshes, blend, depth and sort state | `systems/*.chaos`, `*.nif` | yes |
| Texture pixels, size, format, mip levels | `textures.bin`, `textures/*.tex` | yes |
| Which textures a system uses | `deps.bin` | yes |
| Systems the client lacks | `SystemRecord.flags` | yes |
| A running effect at first sight | 7 s of simulation before the first frame | no, derived |
| Extent on screen, for culling | the box of each simulated frame | no, derived |
| Whether it ends | the loop flag of the tile's node (`NODE_FLAG_LOOPING`) | yes |
| Whether it draws nothing | the frames of the 7 s | no, derived |
| Sprite buffer size | the count each frame; the buffer grows | no, derived |
| Whether all copies look the same | a NIF without particle systems draws no random numbers | no, derived |
| Placed effects that never play (projectile nodes, missing systems) | one walk over the 331 tiles at load | no, derived |
| Texture arrays by size and format | `textures.bin` at load: 18 classes of size, format and mip count (14 without the mip count), 121 textures, 2.38 MB, mostly BC7 | no, derived |
| Hue on the few hued cases | the existing hue table | no, not this package's |

## 3. Evidence

### 3.1 Demand (first investigation, six maps)

| Figure | Value |
|---|---|
| Placed statics whose tile names an effect | 35,139 |
| ... on which at least one effect plays | at most 17,693 |
| ... on which none does: chiefly rocks whose node is for projectiles only (attach mode 2) | 17,446 |
| Effect-only items (no picture of their own) | 143 items, 78 placed, 9,767 statics |
| **Placed effects** (one static can play several at once: a waterfall has up to three) | 21,142 |
| ... that show something (the first investigation had 17,910; 11 of them draw nothing, 3.2) | 17,899 |
| ... drawing sprites only / meshes only / both / neither | 14,425 / 5,542 / 1,146 / 29 |
| Variants among them (a system with one scale, duration and loop flag) | 139 |

The first investigation's summary called the 21,142 statics; its program counts effects (`effects_study.rs`, `placed`).
95 % of the views at zoom 1 hold no effect.

### 3.2 Deriving the facts instead of storing them (probe of this study)

One thread, laptop on mains power, CPU capped at 2.0 GHz, 16 ms steps, 7 s for each seed. The oldest particle of any
variant is 6.7 s old, so 7 s reaches the steady state of all 443 variants. Two runs; the table has the second, on a
quieter machine. The first was up to 8 % slower for the placed variants and 30 % for the others (worst one 11.1 ms).

| | 139 placed variants | 304 other variants |
|---|---|---|
| Decode and prepare: median / worst / all | 0.09 / 0.33 / 13 ms | 0.08 / 1.2 / 31 ms |
| 7 s, one seed: median / worst / all | 0.43 / 9.0 / 118 ms | 0.36 / 6.2 / 230 ms |
| 7 s, eight seeds (one if all copies are the same): all | 904 ms | 1,730 ms |

- Every placed variant can be ready 0.14 s after start-up on one background thread, or on demand per chunk.
- The densest view at zoom 1, 2.5 and 5 is ready from nothing in at most 6, 16 and 18 ms with one seed, and in 36, 78
  and 98 ms with up to eight. One seed can show at once and the others join when they are done.
- Extents: over the next 60 s a frame left the box found in the 7 s in 0.13 % of the frames (median variant; worst
  placed variant 4.5 %), by up to 105 px. So the 7 s box is a loading margin, not a culling box. For culling, the box
  of the current frame is exact and costs 0.03 ms for the densest view at zoom 5, culling of the copies included.
- Endings: 7 placed variants (68 placed effects) end. The stored loop flag says so without any run: in `out/facts.csv` all
  235 variants that end have it clear, and none of the 208 with it set ends within 60 s. The state after 7 s agrees for the
  placed variants, but misses two packet effects that end later (`00001006_fireworks06.nif` at 8 s,
  `00001010_smokepillar.nif` at 48 s), so use the flag.
- The 7 s are for effects that stand on a tile. An effect played by a packet has to start at time zero.
- Drawing nothing: 5 variants (3,243 placed effects): `torchflame.ems` twice, `torchflame02.ems`, `arrow.ems` and
  `smoke02.ems` at scale 0.25. (Corrected later: the last of them does not loop, and does draw at its start.) The rule
  reads only the simulator's output: blend state, sprite colour, and whether a glow
  or colour-replacing map is on the batch. My first version forgot the glow maps and lost three visible sparkles.

### 3.3 Cost per frame with shared simulations (probe; the first investigation had calculated it)

Copies of a variant share up to 1 or 8 simulations with different seeds; each copy is a translation. Update, sprite
output, boxes, culling, and flattening to an 80-byte sprite with a texture number, all on one thread, mean of 600
frames, two runs (quiet and busier machine). Copies were laid at random over the view.

| View (1920x1080) | Copies / variants | 1 seed | up to 8 seeds | Sprite upload, 8 seeds | One simulation per copy |
|---|---|---|---|---|---|
| zoom 1, map 5 (1190,2675) | 313 / 8 | 0.02-0.03 ms | 0.11-0.16 ms | 138 KB | 0.94 ms |
| zoom 2.5, map 5 (1167,1053) | 504 / 21 | 0.05-0.06 ms | 0.23-0.30 ms | 274 KB | 0.90 ms |
| zoom 5, map 5 (1111,1078) | 975 / 24 | 0.06-0.07 ms | 0.30-0.40 ms | 346 KB | 2.09 ms |
| zoom 20, map 5 (741,1385) | 3,448 / 33 | 0.08-0.12 ms | 0.41-0.56 ms | 419 KB | 7.77 ms |
| zoom 20, map 2 (907,1037) | 967 / 60 | 0.19-0.25 ms | 0.84-1.14 ms | 703 KB | not measured |

From zoom 20 statics are radar dots (`RADAR_DOT_MIN_ZOOM`, `statics_collect.rs:2351`), so effects are off there. The
last column is the first investigation's, for all playable copies. The GPU cost is *unknown*: no effect has been drawn.

### 3.4 What the code already guarantees

- `EffectsEcPackage` checks versions, magics, record sizes and every index at open (`lib/udd-assets/src/effects_ec.rs`,
  `from_reader`, `validate`), and the packer decodes every system again after encoding (`udd-conv/src/effects_ec.rs`).
- The simulator runs without the Chaos and NIF compilers: `udd-assets` takes `particle-sim` with
  `default-features = false`, and the probe ran every packed system that way.
- Sprite batches name their texture; `texture_by_name` gives the number. The lookup is part of the times above.

## 4. Options considered

| Option | Verdict | Reason |
|---|---|---|
| A. Keep the format | **chosen** | every need is stored or derived in under 0.5 ms per variant (median) |
| B. Keep and add computed facts | rejected | saves less than 0.5 ms per variant, once; can go stale; details below |
| C. Baked pictures instead of systems | rejected | 128 variants at zoom 1: 523 MB of BC7, 54 MB stored, against 3.77 MB today; blurred closer in, wrong in perspective and the free camera, no variation; about a dozen loops jump at the seam (the count depends on the threshold); most variants are exact, but the worst, a fire, is 60 (grey-green ground) or 105 (snow) of 255 off in 0.1 % of its pixels |
| D. Tables for a simulation on the GPU | rejected | mirrors about 4,900 lines of Rust (without tests) in shaders to save at most 0.4 ms of CPU per frame up to zoom 5, and 1.1 ms in the densest view just below zoom 20 (3.3) |
| E. Pack the textures as an atlas or arrays | rejected | 39 us per texture today; the 18 arrays are built once at load; an atlas breaks wrap addressing and mips |
| F. Move the tile table to `tilemeta.uddp` | rejected | system numbers are only valid within this package; two packages would have to match |
| G. Split tile effects from packet effects | rejected | the whole package is 3.77 MB, and systems load one by one |
| H. Read the client's `.ems` and `.nif` at run time | rejected | brings the compilers and their errors into the app |

**Option B in full**, so that it need not be designed again:

- `metadata/variant_facts.bin`, magic `EFVF`, sorted by system, scale, duration and loop flag. `VariantFactsRecord`: `u32 system,
  f32 scale, f32 duration, u32 flags` (looping, ends, draws nothing, same for every seed), `f32 min[3], f32 max[3],
  u32 warm_up_ms, u32 max_sprites` = 48 bytes. 443 records and the header are 21,280 bytes.
- Facts belong to a variant, not to a system: the same system is placed with several scales and durations. They
  cannot be added to `SystemRecord`.
- `PackageRecord` would need a fourth number, a simulator version: today's three cover the blobs' layout, not what the
  simulator does with them. Somebody would have to raise it by hand at each simulator fix.
- Packing would take 0.4 s (one seed) to 2.6 s (eight seeds) more of CPU time for all 443 variants, by the times of 3.2. The
  53 s of the first investigation were for eight seeds of 60 s each and a search for loop periods. Packing time is therefore
  no reason against B; the other points are.
- Gain: a warm-up shorter than 7 s for quick effects, so part of 0.43 ms per variant in a background job.

The second investigation recommended B. It had no figure for deriving the facts, and this study measured that.

### 4.1 Formats that Bevy or a plugin reads by itself (added 2026-12-24)

The options above are ways to store the effects for our own reader. The user's answer asks for the format that is
easiest for Bevy to read and draw, so this section looks at the formats Bevy 0.20 and its particle plugins read. The
count is over the installed package: 139 placed variants, in brackets their placed effects (21,142). "Complete": all of
the effect survives. "Partly": some of it does, changed or not. The rules of the count are in section 9.

| Format | Complete | Partly | Not at all |
|---|---|---|---|
| `effects_ec.uddp` and the simulator, today | 139 (21,142) | 0 | 0 |
| glTF 2.0, read by `bevy_gltf` 0.20 | 0 | 61 (6,681) | 78 (14,461) |
| `bevy_hanabi` 0.20.0, at most | 59 (12,534) | 50 (3,066) | 30 (5,542) |
| glTF for the meshes and Hanabi for the particles, at most | 60 (12,538) | 79 (8,604) | 0 |
| `bevy_sprinkles` 0.4.0, at most | 47 (10,283) | 62 (5,317) | 30 (5,542) |

Today's row means that the package holds everything the simulator uses; where the simulator itself may differ from the
client is listed in its README. Five of the 139 variants (3,243) draw nothing (3.2), and all five are among Hanabi's 59.
Of the 134 that show something (17,899), Hanabi holds at most 54 (9,291), so about half.

What stops the others, in variants (one variant can have several reasons):

- **glTF**: particles 109, moving textures 50, a second texture 33, blending other than plain alpha 30, animated colour
  or opacity 9.
- **Hanabi**: meshes of the scene 61, a glow or decal texture on the sprites 28, particles that start on the surface of
  a mesh 24, an emitter that moves along keys 7, particles that are scenes themselves 1.
- **Sprinkles**: the same meshes 61, a second texture other than a glow 39, start on a mesh 24, point forces 16, moving
  emitter 7, scenes as particles 1.

**glTF.** Bevy's loader reads movement, rotation, scale and morph weights. Moving textures and animated colours need the
extension `KHR_animation_pointer`, which it does not support. `effect-gltf` writes it, and then the file does not load
at all: of the 110 NIF systems that are placed, exported and given to `bevy_gltf` 0.20.1 without a window, 50 were
refused ("missing field `node`"; 50 variants, 6,442 placed effects). Without those channels all 110 load, and the
waterfalls stand still. glTF also has no additive blending, which all ten waterfall meshes use. One variant,
`00015278_lava_ring_smoke.nif`, keeps a mesh unchanged. The rest can only travel as `extras`, which Bevy hands on as
text for our own code to read. The exporter writes the textures as PNG with one level, where the package has BC7 with
the client's levels. Baking the particles into the files as quads for each frame turns 4 MB into 79 MB (without the
textures), for one seed and one camera direction.

**KTX2 for the textures.** Bevy reads BC1, BC3, BC7 and RGBA8 from it, and Dynamapper has that switched on. But it would
wrap the very blocks `textures.bin` and `textures/*.tex` hold now. `read_texture` is 16 lines and gives the levels in
the order the upload takes them. Bevy makes one GPU texture of each file, and the renderer wants arrays, so that step
stays. Nothing is saved.

**Hanabi.** Version 0.20.0 (2026-11-01) is for Bevy 0.20. It simulates on the GPU and needs compute shaders. An effect
is a text file with a graph of expressions; its documentation calls the saving and loading of effects a work in
progress. The graph can compute nearly any motion, and the count gives it the benefit of every doubt, so 59 is an upper
limit: 12 of them (2,365), mostly fires, shift or scale their texture by a fixed amount, which Hanabi only has as cells
of a flipbook. It would need a converter from our systems to such graphs, which does not exist, and a second format with
a second renderer for the 61 variants with meshes. It has no warm-up setting that I could find, so a fountain would
start empty. Its shader sets depth by distance, and Dynamapper orders by map row first (section 7), so the shader would
need changing (*inferred*).

**Other plugins.** `bevy_sprinkles` 0.4.0 (2026-12-21, Bevy 0.20) also needs compute and holds fewer effects than
Hanabi. `bevy_enoki` 0.8.0 (Bevy 0.20) works on the CPU, but only in 2D. `bevy_magic_fx` 0.21.0 (Bevy 0.20) animates
meshes with moving textures and additive blending, but takes the meshes and materials from code, not from its file.
`bevy_firework` 0.10.0 is for Bevy 0.19. Bevy's own `.bsn` scene files are not released yet. Even glTF with additive
blending and moving textures added by our own code, and Hanabi beside it, would complete at most 77 variants (17,979).

**Pictures for a part of the effects** (option C for some only). The best case is the 32 variants (5,720) that repeat
exactly: the 30 that are meshes only, so the waterfalls and other falls, and two of particles. They take 4.1 MB of BC7
at zoom 1 and 16 MB at zoom 2. Two of them (8 placed effects) jump at the seam. But these are the cheapest to run: the
38 variants whose copies all look the same take 24 of the 325 us that one copy of every variant takes per frame. The
mesh drawing stays necessary for the 31 variants (1,139) with both meshes and particles. A picture has one depth, and a
fall reaches over many rows (section 7). So pictures save no code and hardly any time.

**By the user's measure:**

| | Code to read it | Conversion at load | Fits the drawing |
|---|---|---|---|
| Today | exists, nothing to write | textures none, systems 0.09 ms | yes, lists for storage buffers |
| glTF | more, the simulator stays | PNG to pixels, levels to build | no, needs our shaders anyway |
| KTX2 | the same | the same | the same |
| Hanabi | more, a converter; meshes as today | shaders built for each effect | half the effects, not our depth |
| Pictures | more, a baking step; the rest as today | none | one zoom, one camera direction |

The reader of today's format has 907 lines and the simulator about 4,900. This code exists, as do its load times, so
both count as done. The simulator's lists of sprites and meshes go into storage buffers, the way the statics are drawn.
No other format makes any of it unnecessary. **Today's format is the easiest to read and to draw, so it stays.** If one
day a simulation on the GPU is worth more than all effects looking right, Hanabi is the one to look at again, for the
effects without meshes.

## 5. Proposal

### 5.1 The package: no change

`effects_ec.uddp` stays at metadata version 1. `udd_conv::effects_ec`, `udd_assets::effects_ec` and the installed
package stay as they are. These texts say so, without a repack:

- `docs/TODO.md`, "Effects, Sound": the outcome and a link to this study.
- `lib/udd-assets/README.md`, section `effects_ec.uddp`: "What the package leaves to the reader", with the derived rows
  of section 2.
- The same section and item 26 of `lib/ec-effects/particle-sim/README.md` once named RGBA8 as the packer's default. Both
  were corrected together with this study (commit e883e336): the packer writes BC7 unless `--raw` is given
  (`EffectsEcPackOptions`, `lib/udd-conv/src/effects_ec.rs`), and 223 of the 239 installed textures are BC7.

### 5.2 What the renderer builds at run time (for the later work)

**Superseded.** The module `dynamapper/src/render/effects` exists, but the work that needs no engine is a crate of its
own, [`effect-player`](../../../lib/ec-effects/effect-player/README.md): `VariantKey`, `LoopingVariant` and `OneShot`
took the place of `EffectVariantKey` and `EffectSimulation`. Sprites and meshes both become plain triangles, with one
instance record for each copy, instead of `EffectSpriteInstance`. The frame is stepped in the main world's update, not
in a `Lane` job. The first plan was:

In a new module `dynamapper/src/render/effects/`:

- `EffectVariantKey { system: u32, scale_bits: u32, duration_bits: u32, looping: bool, hued: bool }`: what copies may share.
  `scale_bits` is the absolute scale, as `ParticleEffectParams::node_scale` takes it. `hued` is the node's flag on an object
  with a hue, for NIF systems only: these run at half speed (`HUED_EFFECT_TIME_SCALE`), so they cannot share a simulation
  with an undyed copy. No placed effect is hued today; scene files could place one.
- `TileEffect { variant: u32, offset_x: f32, offset_y: f32, camera_offset: f32 }`: one particle node of a tile, from
  `tileart_roots` and `node`. Left out: attach mode 2, no system, a system without payload. PropertyFlag branches are
  chosen by the static's hue when its chunk is built. One tile (0x36D4, not placed) has a Lod node: take the highest level,
  3, the client's default setting.
- `EffectSimulation { play: Box<dyn ParticleSystemInstance>, frame: RenderFrame, bounds: Option<(Vec3, Vec3)> }`: at most
  `MAX_SEEDS_PER_VARIANT` (8) per variant, one when nothing in it is random. A copy picks its seed from its map cell,
  so the same static always looks the same.
- `EffectSpriteInstance`: 80 bytes, plain (the 17 numbers of `SpriteInstance`, texture layer, state, simulation), in a
  storage buffer as the light sprites (`light_sprite_draw.rs`). `state` points to a table of batch states: blend, alpha
  test, and up to three texture stages (base, dark, detail, decal, glow), as `BatchState` in `render.rs` has them. `EffectPlacement`: 32 bytes per visible copy.
- Work goes through the app's pool: preparing and the 7 s (`WARM_UP_MS`) as `Priority::Ahead` jobs, the frame update as
  a `Lane` job that hands over the finished frame (`app/background.rs`).

### 5.3 Tests

- Kept: `record_sizes_match_the_layout`, `manifest_round_trips`, `package_opens_only_with_its_own_versions_and_magics`,
  and the ignored `effects_ec_package_client.rs`.
- New, with phase 1: over the installed package (ignored without it), every texture a system names resolves, and the 331
  tiles give the expected variants.
- New, with phase 2: no variant has a particle older than `WARM_UP_MS`, so a repack that breaks the assumption fails a
  test and not a picture; the five variants of 3.2 are the only placed ones that draw nothing.

## 6. The later rendering work

**Superseded.** The work of all six phases is done, but the CPU takes longer than its target (`docs/TODO.md`, "Effects,
Sound"). It went by another plan: one way of drawing for sprites and meshes, in a pass of its own instead of the main
pass of phases 3 and 4, and requested effects and spells on top. What was built is in
[Particle effects](../../dev_wiki/rendering/PARTICLE_EFFECTS.md), and what the items show in each style in
[Render style rules](../../dev_wiki/rendering/STYLE_RULES.md), section 1. The first plan was:

| Phase | Work | Check |
|---|---|---|
| 1. Load | `content.rs` opens the optional package; tile table; one `texture_2d_array` per size and format class | unit tests above; start-up time and memory before and after |
| 2. Simulate | variants, seeds, 7 s warm-up, boxes, culling over the anchors of all loaded chunks | same seed gives the same frame; at most 0.4 ms per frame at map 5 (1111,1078) zoom 5; nothing runs when no effect is near |
| 3. Sprites | storage-buffer quads, colour write only (the frame's alpha is KR-like's shadow buffer, `client_night.rs:42`), blend states, the texture stages of sprites (section 7), order; decide depth (section 7) | one variant on flat ground against `raster::Canvas::draw_group`; Enhanced Client screenshots; GPU time of the pass |
| 4. Meshes | static vertex buffers, their texture stages, scrolling and morphs. Waterfalls and lava falls are here | same comparison; a waterfall, a lava fall and a moongate against client screenshots |
| 5. Rules | setting beside `effect_items_as_sprites`; an effect-only item loses its Classic picture only where its effect draws and lasts; off from zoom 20; hue cases | captures in Classic, Enhanced, KR-like and UOD-Painterly, day and night, setting on and off; off is pixel-identical to before |
| 6. Close | CPU and GPU timing, state stress run, DXC shader check, documentation | the profiling, state-stress and DirectX skills; frame targets of `docs/TODO.md` hold |

Of the 17,899 placed effects that show something, phase 3 completes 11,211 and phase 4 the other 6,688. (14,425 have sprites
only, but 3,214 of these draw nothing: `torchflame.ems`, `torchflame02.ems` and `smoke02.ems` at 0.25.) Each phase can be merged
alone: the setting that turns effects on is off until phase 5 is done.

## 7. What is not known

**What would reopen the format question:**

1. The warm-up shows on a slower machine (effects visibly late after a teleport). First remedy: one seed first, the
   others after. Only then option B's `warm_up_ms`.
2. The GPU cost of blended sprites is too high at zoom 2.5 to 5. Then fewer or simpler sprites, or pictures for the
   heaviest variants. Pictures would be an added entry kind, not another format for all.
3. Another program must know an effect's extent without the simulator. None does today: `uddp-inspector-gui` runs it.

**What could need a repack, in the same format:** 15 of the 121 textures have one mip level only, as in the client; 6,550
placed effects use one, 3,318 of them visible (crystal sparkles 2,228, coals 999). Zoomed out they are sampled without mips and
may shimmer (*inferred*). If they do, the packer can store a full chain: `mip_count` is already in the texture record.

**Open for the rendering, not for the format.** All of these points are settled since, and the list is kept for its
figures:

- depth, blending, destination alpha and night:
  [Particle effects](../../dev_wiki/rendering/PARTICLE_EFFECTS.md). An effect stands in the order where its item stands,
  is blended on 8-bit values in a layer of its own, and the night darkens it as the clients' night does;
- the client's clipping and the black squares are faults of the client and not copied:
  [Render style rules](../../dev_wiki/rendering/STYLE_RULES.md), section 8;
- texture stages, the camera and the copies in step:
  [`effect-player`](../../../lib/ec-effects/effect-player/README.md). A state has up to four stages; all effects are
  seen from the client's own camera and drawn in the plane of upright art; each further seed is a part of its cycle
  older.

The first text was:

- **Depth.** Effects reach far from their static: 6,866 placed effects reach more than 88 px (four rows) below it, and
  four falls up to 1,835 px at zoom 1. Dynamapper orders by row first (`art/depth.wesl`), so with its static's depth
  alone a fall would be hidden by the land in front of it (*inferred*). A depth per sprite and per mesh vertex is the
  likely answer; phase 3 tries it on the sprites of a lava fall, phase 4 on a waterfall.
- **The client's clipping.** Its camera keeps depths 8 to 12 and stands 10 units away (confirmed in `uosa_effects.md`), so
  sprites more than about 2 units nearer or farther should be cut (*inferred*). Yet every sprite of the four
  `crystal_sparkle` scripts (2,228 placed effects) lies 2.0 to 3.6 units nearer. Either they never show in the client or the
  reading is incomplete. A client screenshot of the crystals 0x2206 to 0x2216 decides it. It also decides how wide the
  swamp and lava bubbles really are. The `particle-sim` README does not list this point.
- **Blending.** The client adds and blends 8-bit values, our main pass linear light: two additive layers of 0.5 give 1.0
  there and about 0.69 here (*calculated*). Whether that matters is for the eye, on a clip.
- **Black squares** of `00014154_sparkle` (6 placed effects): no packing loss. The core sprites blend SrcAlpha / InvSrcAlpha and
  have a detail and a glow map but no base map, and in the client only the base map gives alpha (confirmed rule,
  `uosa_effects.md:899-915`). So the texture's alpha, which is stored, is not used, and its dark surround covers the ground.
  That the client shows the squares follows from the rule (*inferred*, no screenshot). Whether to copy them is for the eye.
- **Texture stages on sprites.** 41 placed NIF systems (3,463 placed effects) draw sprites with two or three stages, 24 of them
  (2,934) without any mesh, so phase 3 needs the stages. At most 115 placed effects use two different textures on a sprite.
- **Destination alpha.** Three placed systems (184 effects) blend with it. The client's back buffer reads 1 there (confirmed),
  but our frame alpha is the shadow buffer: use One for DestAlpha and Zero for InvDestAlpha.
- **Night.** No day or night level enters the client's effect materials (`uosa_effects.md:738`). In our main pass the night
  composite would darken them. Whether the client's own lighting pass darkens its effects afterwards is *unknown*.
- **Camera.** NIF sprites are turned to the camera by the simulator (`set_camera`), so a shared simulation fits one view
  direction. In perspective and the free camera the copies share the direction of the view's centre, or the shader turns them.
- **Copies in step.** All seeds run the same 7 s, so effects driven by controllers pulse together, for example the 603 swamp
  bubbles (`00012865_bubble_swamp`, 3 s cycle). A different warm-up length for each seed avoids it.

## 8. For the user to decide

1. **The format**: decided, it stays (the user, 2026-12-23: keep the current one if it is the easiest for Bevy to read
   and draw; section 4.1 found that it is).
2. **Effects that end** (7 variants, 68 placed effects): decided, none of them plays on a placed item, and their items
   keep their picture (the user, 2026-12-31). The client plays them once and then shows nothing.

Blending: built exactly as the client's, in an 8-bit layer of its own. In the main pass, the simpler way recommended
here first, a field of fire looked plainly different.

## 9. How it was measured

Three throwaway programs over the installed packages and the client's map files, none of them in the repository: one read
the real package with the real simulator and counted the placed statics (`effects_study.rs`), one timed the 7 s and the
shared simulations without the Chaos and NIF compilers, and a few Python scripts counted texture classes, mip levels, texture
stages and blend factors. The `out/*.csv` files named above are theirs. The sources and the tables lie in the scratch
folder of the machine they ran on, under `notes/effects-storage-format`. The timings ran with the skill
`shared-machine-runs`, on mains power.

**Section 4.1** came from two more throwaway programs. One read the 139 placed variants from the installed package with
`EffectsEcPackage`, listed what each drawn part uses, and exported the 110 placed NIF systems with `effect-gltf`, with a
2x2 picture in place of every texture. The other loaded these files with `bevy_gltf` 0.20.1 (its source is the same as
0.20.0) without a window. A Python script sorted the variants. The counts of sprites, meshes and both agree with 3.1.
What the formats can hold was read in the source of the released crates and in their documentation, not tried on the
GPU. Rules, always in favour of the other format:

- Parts that are never drawn (hidden, or not in the scene) do not count.
- glTF: a mesh is unchanged with plain alpha blending, at most a base texture, and only its node or its morphs animated.
  Depth and sorting flags, lights and the alpha test are not held against it. Particles do not survive.
- Hanabi: every motion, force, colour or size curve, on/off switch and cell animation counts as kept, and so do all
  blend pairs of the sprites. A dark or detail texture counts as kept, glow and decal textures do not, because its
  textures can only multiply.
- glTF and Hanabi together: an emitter that moves along keys counts as kept, carried by a glTF node.
- Sprinkles, an upper limit: the same, but a glow texture is kept and other second textures and point forces are not.
- The 325 us is the sum of update and sprite output over the 139 rows of `out/cost.csv` (*calculated*).

Sources, read on 2026-12-23 and 24: [bevy_gltf](https://docs.rs/bevy/latest/bevy/gltf/index.html),
[the request for KHR_animation_pointer](https://github.com/bevyengine/bevy/issues/20554),
[bevy_hanabi](https://docs.rs/crate/bevy_hanabi/latest), [bevy_sprinkles](https://github.com/doceazedo/sprinkles),
[bevy_enoki](https://docs.rs/crate/bevy_enoki/latest), [Bevy's list of plugins](https://bevy.org/assets/), and the
crates' sources from crates.io.
