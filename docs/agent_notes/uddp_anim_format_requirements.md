# Mobile animation storage: needs, constraints and decisions

What the animation, gump and land packages have to do, what the client data allows, and what the user decided. **Live
today:** the mobile animations ship as BC7 atlas pages (RGBA8888 when packed lossless), Zstd is the only general codec
beside LZ4 HC, gumps are BC1 or BC7 by their colour space, Classic land stays lossless, and Dynamapper encodes the
frames it makes to BC7 on the GPU at run time. **Decided but not built:** the custom body and wear table, the
item-to-wearer rows, and [lossless Classic equipment and wearers](#8-decisions). The indexed lossless layout that the
study recommended in November 2026 was not built; what was built instead is the user's default of 2026-11-22: "at this
point in the converter I'd always default to block compressed textures".

Where the rest lives: [UDDP_FORMATS.md](../dev_wiki/UDDP_FORMATS.md) the format; [the codec
study](proposals/2026-11-01-mobile-anim-codec.md) every size, timing and dead end;
[atlas_page_compression.md](atlas_page_compression.md) page codecs and the BC7 encoders;
[bc7_anim_supercompression.md](bc7_anim_supercompression.md) how the BC7 pages are coded;
[mobile_animation_motion.md](mobile_animation_motion.md) how the frames move and look.

## 1. Needs

Stated by the user, most important first.

| # | Need | Note |
|---|---|---|
| 1 | **Frame decoding comes before size** | Hundreds of different NPCs and actions on one screen: "size is very important but even more important is frame decoding" |
| 2 | **No stutter when new mobiles appear** | The official Enhanced client's defect |
| 3 | **Size is very important** | Upscaled art makes it matter more |
| 4 | **Colour fidelity** | A lossy form is the user's choice after seeing it |
| 5 | **32-bit colour for custom animations** | A restricted palette is only for official art |
| 6 | **Upscaled sprites** | Chosen at conversion or inspection time; before conversion is preferred, since more filters work there |
| 7 | **Dynamapper reads only UDDP, never UOP** | Animation data in other client files, such as `tileart.uop`, must be carried into the package |
| 8 | **Custom animations in the MUL files survive conversion** | See [below](#custom-animations-in-mul-files) |
| 9 | **A custom table for bodies and worn items** | It adds bodies such as dwarves and per-wearer frames of existing items (2026-11-05). See [Decisions](#custom-body-and-wear-table-to-build) |

What follows from them:

- Frame numbers stay stable, because `AnimationSequence` frame effects and skipped frames refer to them.
- Whether a frame exists is answered from an index, never by a decode.
- **Classic equipment needs the wearer and the tile's appearance.** The client tests the UOP flag on the object drawn,
  not on the id it asks for, and a flagged wearer's item takes its UOP body from the tile's `tileart.uop` appearance: a
  gargoyle in tile 42002 draws UOP body 1525, an unflagged id. So the Classic package must carry the tile-to-appearance
  data and `IsMountBody`'s list. Its reader's `animation()` follows the rule for a mobile's own body only. Trace:
  [uop_reachability.md](../client_research/ghidra-classic-frames/results/uop_reachability.md).

## 2. Constraints

### The data

- Frames are small and tiny frames dominate the counts: equipment is about 80 % of all frames, while creatures hold most
  of the pixels (Enhanced: monsters 52.1 %, animals 23.2 %). The largest body, Enhanced 1288, has 1600 frames and 139.6
  Mpx.
- Only 31–44 % of a cropped frame's box is painted.
- Enhanced has one palette per action. Across a body the colours differ: only 5.7 % of bodies fit one 256-entry palette.
- 19 % of Enhanced pixels are partly covered, in 16 levels.
- 96 % of Enhanced actions play at 9 fps. Five directions are stored and three are mirrored.
- Frames are redrawn, not shifted, so there is no motion to reuse.
- **The wear check compares action maps only** (`BuildLayers`, "Not letting a %u(sq %u) wear a %u(sq %u)"). Both clients
  already hold per-wearer rows, with no fixed list of races: Enhanced in `tileart.uop`'s appearance filters (346 of 1126
  wearable tiles), where `AppearanceFilterByOwnerBodyType::Apply` takes the first match; Classic in `Equipconv.def` (104
  rows). No package carries them yet.
- On disk the Enhanced and Kingdom Reborn textures are mostly DXT5: `LegacyTexture.uop` 100 % in both clients,
  `Texture.uop` 85.4 % / 96.2 %, `TerrainTexture.uop` 95.3 % / 89.8 % of the decompressed bytes. Their animation frames
  are palettes and runs.

### Custom animations in MUL files

Shard and mod makers add or replace animations with MUL tools, and the converter keeps what they added. It walks every
idx slot of `anim.mul` to `anim6.mul` with data, whether or not a def file reaches it, and reads `Body.def`,
`Bodyconv.def` and `mobtypes.txt` from the install being converted.
`lib/udd-conv/tests/integration/mobile_anim_custom_mul.rs` covers this.

- **Palette index 0 can be opaque black.** No shipped pixel uses it, but a custom entry may, and the client draws it.
- **Runs outside the declared frame size are kept.** The client places runs from the anchor and clips only to the screen
  (`DrawFrameRle`, 7.0.102.3), so a MUL frame grows to hold every run. No shipped frame needs it.
- **A side above 2048 is refused** with a warning. Frames near that limit may not fit the 2048 page with its gutter
  (untested).
- **Custom UOP frames are not safe yet:** `AnimationFrame*.uop` frames are clipped to their declared size, and one wider
  or taller than 1024 is blanked silently (`lib/uocf/src/classic/animation/animationframe_cc.rs`).
- When a package holds a MUL and a UOP entry for one action, the reader takes the one the client would: UOP when the
  `mobtypes.txt` row has flag 0x10000, otherwise MUL.

### Orphaned art in the shipped MUL files

174.66 MB of the shipped `anim*.mul` files is reached by no idx entry: 69,289 complete entries and 414,461 frames
(scanned 2026-11-02; the script is not in the repository). 12.61 MB is byte-identical to a referenced entry, 19.92 MB
shares a palette with one, and 142.13 MB matches no referenced MUL entry (it was not compared with the
`AnimationFrame*.uop` art). The bytes have no body id, so no package takes them. The largest blocks:

| File, offset | Size | Contents |
|---|---:|---|
| `anim2.mul` 0x8B678CF | 57.8 MB | Very small sprites, mostly grey |
| `anim5.mul` 0x29F45B8 | 33.0 MB | Large, detailed red and purple dragons |
| `anim4.mul` 0x3D402CB | 24.4 MB | Robed figures; about half identical to bodies 505–515 |
| `anim3.mul` 0x2C83146 | 10.6 MB | Armour pieces and robes; many share palettes with bodies 455 and 458 |
| `anim3.mul` 0x1D1EF47 | 8.9 MB | The same kind of art; many share palettes with body 468 |

### Minimum GPU and platforms

The user's bar (2026-11-04): GTX 900 and 10 series, AMD Polaris, and integrated GPUs at 60 fps or more at fullscreen.
The ideal reach is web, mobile, Apple, Windows and Linux. No block format covers all of these. Vulkan, WebGPU and Metal
expose BC1 to BC7 as one feature, so BC1 reaches no device that BC7 misses. Support as browsers report it to
web3dsurvey, read 2026-11-04:

| Platform | BC1 to BC7 | ETC2 | ASTC |
|---|---:|---:|---:|
| Windows | 100 % | 0.02 % | 0.02 % |
| macOS | 88.33 % | 95.82 % | 95.82 % |
| Linux | 78.7 % | 71.87 % | 64.71 % |
| Chrome OS | 81.72 % | 99.78 % | 98.34 % |
| iOS | 57.28 % | 99.92 % | 99.92 % |
| Android | 34.87 % | 99.94 % | 99.94 % |

By vendor, BC is 100 % on AMD, Intel and NVIDIA, 79.6 % on Apple, 73.43 % on Qualcomm and 0 % on ARM, Samsung, Huawei
and Imagination. ASTC is 0 % on AMD and NVIDIA and 19.66 % on Intel. So phones and Apple need their own pack: ASTC 4×4
where the desktop takes BC7, ETC2 RGB8A1 where it takes BC1. The codec study has [their quality on our
frames](proposals/2026-11-01-mobile-anim-codec.md#block-formats). WebGL2 has no storage buffers, which the renderer
uses, so the web needs WebGPU.

**A format branch can cost the other path.** A shader reserves registers for the branch not taken: several Mali Valhall
GPUs halve their threads above 32 work registers, and Intel drops from SIMD16 to SIMD8 at 64.

## 7. Never-drawn art

Some shipped UOP frames are never asked for by the Classic client with its shipped tables. The proof, with addresses, is
in [uop_reachability.md](../client_research/ghidra-classic-frames/results/uop_reachability.md).

| Body | `mobtypes.txt` | Shipped size | Drawn? |
|---|---|---:|---|
| 198 | Chaos Variant | 44.9 MB | no shipped row or table leads to it |
| 197 | Order Variant | 39.5 MB | the same |
| 267 | Troglodyte | 0.8 MB | the same |
| 1525 | EQUIP_Tabbard_Gargoyle | 0.8 MB | yes, by a gargoyle wearing tile 42002 |

Enhanced has about 3.3 MB of such art (bodies 344, 679, 827) under a rule of its own.

**Keep every entry the idx or UOP table holds.** Leaving art out is unsafe by default: a shard can route any body, a
server can send tile 197, 198 or 267 on a layer of a flagged mobile, and an edited `mobtypes.txt` would reach the rest.
It could only ever be an opt-in flag that works from the install being converted, never from a fixed list of official
bodies.

## 8. Decisions

By the user unless marked. The section number is cited by code.

### Format and loading

- **Decode speed outranks size**, and the format is free to change: the packages have not shipped. The line is 300 new
  actions drawable in about 250 ms on 4 threads.
- **All frames are kept** (2026-11-04): no tier with half the frames rebuilt by interpolation.
- **Lossless and lossy are both supported,** chosen at pack time (2026-11-05). Lossy, BC7, is the default since
  2026-11-22.
- **The lossless codec is zstd 19, not LZ4 HC** (2026-11-19). It saves 155 MB on Classic and 387 MB on Enhanced on the
  layouts studied, and loads the median crowded area in 48 ms at worst on 4 threads. LZ4 HC stays only for a payload
  that grows by at most 20 %.
- **JPEG XL is gone** (2026-11-06). zstd 19 was smaller on the art packages (`tex_art_cc` 48.66 MB against 50.32,
  `tex_art_ec` 58.19 against 69.20), decoded 4–22 times faster on gumps and land with one thread against twenty, and
  libjxl blocked the MinGW Windows build.
- **Compile only the pipelines a package's formats need,** at startup (2026-11-05). A package's formats do not change at
  run time, so a package with one format gets one pipeline with no format branch.
- **Runtime BC7 is on for the frames we make** (in-betweens and 2x upscales), encoded on the GPU. It was off while only
  a CPU encoder existed.

**The loader** (2026-11-19):

- 144 fps is the floor at peak load, with many animations asked for on one frame. Decoding runs on a pool of 4 threads
  and uploads are capped per frame. A busy crowd may appear over about 1 to 6 frames if nothing stutters, each mobile as
  soon as its own frames are in.
- On appearance: the movement set (stand, walk, run, and the mounted ones when mounted), the faced direction first, the
  others over the following frames. Attack, hit, casting and death load on first request.
- One LRU cache with a VRAM budget and an idle timer of 5 to 10 minutes. What a mobile in view is drawing is never
  evicted. Death is released after it plays, except its last frame while a corpse shows it. Reserving every stream of a
  body when it appears was set aside: a crowd's bodies hold 10–35 times what their drawn actions do.
- As built (`dynamapper/src/render/mobiles/`): a clip is one action in one direction, decoded on the background pool
  when it is first drawn; a full atlas empties the page used longest ago, and a page idle for 300 s is released
  (`IDLE_PAGE_RELEASE_SECS`). Loading the rest of the movement set ahead is not built.

### Classes of body

Which bodies are wearers, equipment or creatures comes from the body's creature placeholder in `tileart.uop` (tile
`10000000 + body`), the most consistent of three sources tried (2026-11-04). All 1143 placeholders agree between the two
clients' files on body type and race.

| Class | Rule |
|---|---|
| Wearer | The placeholder sets race (key 9). 13 bodies: humans 400–403, elves 605–608, gargoyles 666, 667, 694, 695, and 1253 |
| Equipment | No race, on a wearer's action map (400, 666 or 1253). This includes bodies `mobtypes.txt` lists as HUMAN, such as 183–186 |
| Creature | Any other map, so orcs (17), lizardmen (35) and ratmen (42). Body 990 is listed HUMAN but plays its own map |
| No placeholder | `mobtypes.txt`, then any worn tile that reaches the body |

The `Wearable` flag alone is not enough: wearable tiles also point at 10 monster-sized bodies such as 735, and at the
gargoyle bodies 666 and 667. No PartialHue tile of `tiledata.mul` reaches a body this rule calls a creature.

**Classic equipment and wearers are BC7 like the creatures, with a stored grey mask** (the user, 2026-12-31). That replaces
the decision of 2026-11-05 to keep them lossless: the mask keeps which texels a partial hue takes, at every upscale, and a
package keeps one pixel format ([figures](atlas_page_compression.md#lossless-or-blocks-collection-by-collection)).

### Exact greys and partial hue

The Classic client hues only pixels whose three 5-bit channels match (`(c & 0x3FF) == c >> 5`,
[traced](../client_research/ghidra-classic-frames/results/classic_frames.md)), with the red byte as the key. BC1 breaks
that test on 30.60 % of Classic's grey pixels at 5 bits. So `mobile_anim_cc` stores [which texels are
grey](atlas_page_compression.md#the-mask-in-mobile_anim_cc) in every frame. Partial hue reaches a body in two ways:

- by tile flag: 107 worn tiles with PartialHue reach 76 animation ids, and 12708 tiles that are not worn flag their art;
- by the hue's 0x8000 bit, which a server can set on any body (ServUO's `RandomSkinHue` does), so creatures
  have masks too.

The Enhanced client has no such test on animations: hueability comes from the palette's flag, which `mobile_anim_ec`
packs as a mask.

### Custom body and wear table (to build)

Decided 2026-11-05 for need 9, to be built with the animation format's next change; [docs/TODO.md](../TODO.md) tracks
it. One strict KDL file goes to the packers (the ids are made up):

```kdl
// Like a mobtypes row, plus what mobtypes can't say.
body 2100 kind="wearer" race=3 gender=0 actions=400
body 2200 kind="equipment" actions=400

// Same item, other frames, on one wearer. Like an Equipconv row.
wear tile=5141 on=2100 body=2200 gump=72200
```

- **Priority:** the table, then the client's own rows and the placeholder rule, then `mobtypes.txt`, then worn tiles,
  then lossless.
- **Packages store the result,** so the renderer never reads the rule, the table or a `.uop` file. A change means
  repacking.
- **It can override official bodies,** and an optional `coding="lossless"` forces that on one body. Race is an open
  number.
- **These fail the pack:** an unknown key, a duplicate row, a body with no frames, and equipment whose map differs from
  its wearer's, which the client only skips silently.
- **Frames are not its job.** They still come from UOP, MUL or custom 32-bit art (need 5).
- **A new wearer starts on an existing map,** such as dwarves on 400. An item with no version for it then draws the
  human one.

### Gumps

- **Classic single gumps are lossless** (the user, 2026-12-31): BC1 showed on coloured buttons and icons drawn enlarged
  and lost greys that hues need; lossless costs 23 MB of disk and no video memory, since the CPU decodes them
  ([measured](atlas_page_compression.md#what-bc1-still-loses-with-the-mask)). `--bc1` still packs them so.
- **Enhanced gumps take BC7, or BC1 in Classic colours** (2026-11-06), with no BC3 and no list of soft-alpha gumps: "I don't
  like the idea of a manually curated list of gumps that have or do not have soft alpha, i'd rather use bc1 for cc or cc
  style ec fallbacks and bc7 for ec specific gumps (both paperdoll and not)". Classic treats black as transparent, which
  is BC1's one-bit alpha. 171 Enhanced gumps have soft alpha, and BC1 loses the shadows of eight of them (1900,
  1905–1911) entirely.
- **An Enhanced gump in the Classic colour space takes BC1 too** (`is_in_classic_colour_space`): alpha only 0 or 255,
  and the low 3 bits of every opaque channel clear. The rule picks exactly the 2216 gumps of Interface.uop that repeat a
  Classic one, and reads no Classic file, so `gumps_ec` stays self-contained.
- **Block formats store premultiplied gumps** (2026-11-05), which removes the edge bias of filtered straight alpha at no
  cost: at zoom 1.0114 it darkened the edges by 1.5–2 points.
- **The paperdoll stays lossless, and nothing can store it lossy** (2026-12-24: "let's keep it lossless and block lossy
  compressions for paperdolls"). Atlas pages and `paperdoll_ec` frames have no other format, the single-gump writer
  keeps every paperdoll gump RGBA8888 (`is_paperdoll_gump_id`), and `udd-cli tool validate` fails a gumps package that
  holds one as BC1 or BC7 (`PAPERDOLL_LOSSY_REFUSAL`).
- **Why:** both clients hue the paperdoll on exact greys only, indexed by the red byte ("we can't lose exact grays"), and
  BC7 kept the red byte of the body gumps on only 20.7–25.7 % of the greys. These are gumps 12–15, 665 and
  666 as single gumps and 51253 on an atlas page (`PAPERDOLL_BODY_GUMP_BY_BODY`; Enhanced
  `SelectPaperdollBodyGumpForBody` 0x0050d1c0, Classic 7.0.102.3 `DrawPaperdollGumpLayers` 0x0051a4a0). The Enhanced
  client hues every paperdoll layer that way (`UOPaperdoll::DrawGumpLayer` 0x00509b30,
  [traced](../client_research/ghidra-paperdoll/results/uosa_paperdoll.md)).
- **BC7 on the paperdoll's pages with a mask of the hueable greys: measured and declined** (2026-12-24). The mask stores
  which texels are grey before encoding, as `tex_art_cc` does for PartialHue items (`SLOT_FLAG_GREY_MASK`). It works, but
  the paperdolls are hued and composed on the CPU (`ui/dialogs/gump.rs`), so BC7 saves about 1 MB of disk and no video
  memory:

  | Pictures | Now, Zstd 19 | BC7 + mask, Zstd 19 | Hued, median SSIMULACRA2 with the mask / without |
  |---|---:|---:|---|
  | `gumps_ec` pages, 1306 gumps | 2.53 MB | 1.39 + 0.10 MB | 79.8 / 61.3 (not hued: 79.7) |
  | `gumps_cc` pages, 1298 gumps | 1.67 MB | 1.35 + 0.12 MB | 79.2 / 59.8 (not hued: 79.0) |
  | `paperdoll_ec` frames, 1441, masked already | 9.43 MB | 10.50 + 0.33 MB | 85.0 / not measured (not hued: 80.0) |

  - Sizes are the stored rectangles without page gutters, from the packages of 2026-11-23; 25 hues of 3000.
  - The mask doesn't keep the grey's level, which picks the hue's colour. In `gumps_ec` 25 % of the hueable texels keep
    their red byte, 95 % stay within 8 (one of Classic's 32 steps), and 1 % of the hued pictures score under 20.
  - The frames come from palettes, which Zstd packs better than BC7.
  - Lossless planes with a Paeth predictor give 2.27 MB for `gumps_ec`, and 21.8 MB, far worse, for the frames.
  - An upscaled package would gain a mask even without BC7: an upscaler blends the greys away, and the paperdoll tests
    the stored texel.
  - Program: `tools/udd-devtools-cli/examples/paperdoll_bc7.rs` (features `dev-tool-tests,bc7-supercompress`).
- **Two ways to pack the repeated gumps, both supported** ("i'd keep the ability to both share cc gumps and pack them
  into ec gumps file"). Dynamapper looks an Enhanced gump up in `gumps_ec` and falls back to the Classic source
  (`content/gumps.rs`).

| `gumps_ec` | Lossless | Lossy | Needs `gumps_cc` (45.61 / 20.84 MB) |
|---|---:|---:|---|
| Every single gump BC7 (rejected) | 84.15 MB | 40.49 MB | no |
| B: the repeated gumps as BC1 inside, the default | 84.15 MB | 34.35 MB | no |
| C: left out, `pack-ec-gumps --share-with`; `uddconv.py` does this unless `--no-gump-sharing` | 69.69 MB | 27.82 MB | yes |

The lossless sizes are near today's packs at Zstd 7; at Zstd 19 the same client files give 39.45 MB for `gumps_cc` and
77.07 for B. Today's pair, `gumps_cc` lossless and `gumps_ec` as C in BC7, is 47.8 + 32.8 MB for the patched clients.

C leaves out 2212 gumps, not 2216: the body gumps 12–15 must match byte for byte, because the Enhanced paperdoll keys
each layer on its first texel's colour whatever its alpha, and their transparent texels differ.

Gumps come from Interface.uop only. The Enhanced client's `gumpartLegacyMUL.uop` adds nothing: every id is also in
Interface.uop.

Quality on 3403 single gumps, SSIMULACRA2 over grey 128 (2026-11-06): `gumps_cc` BC1 has a median of 79.4 and a worst of
24.3. On `gumps_ec` BC1 has 79.6 and 19.9, BC7 82.1 and 26.1. The worst BC7 gumps are all small, 64x23 or less.

### Land

- **Enhanced land takes BC7** (2026-11-05): 9.04 MB against 17.20 MB lossless, a median of 93.6 and a worst of 78.0
  (89.1 among opaque textures). At zoom 1 the Britain cobblestones show visibly less green moss, in block-sized patches,
  which the score per texture does not see. On the study's bench BC3 had the higher median (98.8 at 6.5 MB, against 93.7
  at 9.2) but the lower worst (86.1 against 88.8). BC7 should win both, which points at the CPU encoder; not measured
  again.
- **Classic land stays lossless in every pack** (2026-11-05, on 12.6 MB of BC7 against 11.2 MB lossless). On the package
  of 2026-11-23, with 4116 textures, BC7 is 17.4 MB against 18.6, at a median of 76.1 with 30 % of the textures at 80 or
  more (81.8 and 65 % at the Fast profile, 19.9 MB), and saves VRAM: 108 MiB down to 27 with every page loaded. The
  packers refuse it (`CLASSIC_LAND_LOSSY_REFUSAL`).

## 9. Options set aside

The codec study lists [every dead end](proposals/2026-11-01-mobile-anim-codec.md#dead-ends). These were the user's
choices, or may return.

| Option | Why not | Returns if |
|---|---|---|
| Colour under transparent pixels in lossy packs | About +5 % on disk, and it helped only straight alpha (2026-11-05) | |
| LZ4 HC with a dictionary | 4.2 % smaller on Classic, not worth slower loads and the extra data (2026-11-05) | |
| Classic BC1 with a mask for partial hue | The mask keeps which pixels take the hue, but BC1 still moves the grey level that picks the colour (2026-11-05) | |
| Row spans held in linear memory | Lossless at 0.97 × BC7's VRAM on Enhanced, but 1.99–2.13 × BC7 on the GPU | a device proves too small |
| ASTC 4×4 | Larger than lossless on disk | phones need it |
| ASTC 6×6, ETC2 RGB8A1 | Both under the 80 line; ETC2 loses 11.582 % of Enhanced's painted pixels | the user accepts them by eye |
| Basis Universal | No row both smaller and better than the plain format beside it | one file for every GPU matters more than size |
| An opt-in flag that leaves out unreached art | See [Never-drawn art](#7-never-drawn-art) | the user asks |
