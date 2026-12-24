# GPU frame profile

Where the renderer's GPU time goes, which optimizations are in the code and why they work, and which ideas were measured
and turned down. How to measure is in the [renderer-profiling skill](../../skills/renderer-profiling/SKILL.md); the
targets and today's frame times are in [fps_and_cpu_targets.md](fps_and_cpu_targets.md).

Today the land is the largest item in every frame with EC land, the art's fragment shader comes second, and Classic at
zoom 1 waits for the CPU. All figures are from a Radeon 880M (RADV gfx1150, ACO, Mesa 26.2) in a window of 1900x1000
unless a line says otherwise. A figure tells why a decision fell, at the commit of its date. It is not today's frame
time.

Two notes own neighbouring subjects: [ec_terrain_stack_cache.md](ec_terrain_stack_cache.md) the EC land's cache, and
[shader_compile_progress.md](shader_compile_progress.md) the registers and waves of the land shader.

## Ranked optimizations

The numbers are fixed: shader comments and other notes cite them.

1. **Corner and quad index from the vertex index** (2026-12-07, `art/batch_mesh.wesl`). Fetching 56 bytes a vertex cost
   3.6-4.2 ms a pass at zoom 50. The mesh keeps one 4-byte attribute that no pipeline reads. Pixel-identical.
2. **Row bands of a static batch** (`STATIC_BATCH_BAND_ROWS`, 64 rows). Each band is an entity with its own box, turned
   45 degrees about Y, and Bevy culls it per view. It works because `sort_static_chunk_instances` orders by
   `static_depth_key`, whose first part is the row. Bands of 32 rows gain nothing and split the chunks at zoom 1; bands
   of 128 lose 0.4 ms of GPU in Classic. Picking keeps whole chunks, and the shadow pass one entity a chunk.
3. **Flat values read from the instance in the fragment shader** (`art/main.wesl`): color, uv_b, depth class and
   wetness. The vertex outputs went from 7 to 5 slots. The view depth stays a flat vertex output on purpose: it shares
   the instance index's slot, and recomputing it raises the pixel shader to 72 VGPRs and 14 waves. Packing the
   reflection and shadow coordinates together saves no slot. The same change in `ground.wesl` was slower in KR-like
   (+0.23 ms in the city, +0.08 ms in the mountains) and stays out.
4. **The KR-like client filter** (`client_filter.wesl`). The cost was the wrap by an integer remainder, eight remainders
   a tap. With one an axis the city went from 13.59 to 8.36 ms of GPU, and zoom 4.9 from 19.62 to 15.33. With the user's
   approval (2026-12-07) a sprite has no mip box under two texels a pixel
   (`CLIENT_FILTER_MIN_SPRITE_BOX_FOOTPRINT_TEXELS`): 0.56 ms less in the city, 0.039 % of its pixels off by more than 2
   levels, at most 15. Elsewhere, nearer than zoom 20, up to 0.19 % of a KR-like capture moves by more than 4 levels, at
   most 149 (a carpet's pattern). The land keeps its box. Tried and turned down:

   | Idea | Result |
   |---|---|
   | `gather` for an early alpha test | slower than the fix above |
   | a branch around the wrap | the compiler flattens it |
   | the taps in a loop of pairs | 0.3-0.5 ms slower |
   | one 3x3 window of 9 loads | exact, but 16 to 10 waves and 0.28 to 1.12 ms slower |
   | a separable 3x3 window | 14.8 to 28 % of the pixels change, 0.86 ms slower at zoom 4.9 |
   | the filter compiled twice, with and without the wrap | at most 0.2 ms in the city, none at zoom 4.9 |

   See also [the pass at zooms 4.9 to 19](#the-pass-at-zooms-49-to-19).
5. **Sprite instances of 128 bytes instead of 160** (`SpriteInstanceBits`, 2026-12-15): Classic at zoom 50 from 8.0 to
   7.6 ms.
6. **One batch for the glow sprites** (2026-12-17, `light_sprite_draw.rs`, `light_sprites.wesl`). They were
   40,000-50,000 entities at zoom 50. At the 60 fps cap a frame there takes 4.2-4.7 ms of CPU by day instead of 7.1-7.3,
   and 5.1-5.3 at night instead of 20. By day the 95th percentile frame is 0.3-0.7 ms longer. The first scan for lights
   reads 30 textures at once and takes 24 ms.
7. **Classic's transparent pass at zoom 50** (2026-12-14): a card whose decoded art has no texel between 0 and the
   cutoff draws nothing in it. The flag is measured from the decoded page, because Classic art is binary but its BC7
   pages decode a few ghost texels. Details: [fps_and_cpu_targets.md](fps_and_cpu_targets.md#classics-transparent-pass).
8. **Fog at half resolution** (`fog_density`, `fog_composite`, accepted by the user 2026-12-15): 0.92 to 0.36 ms, and
   2.32 to 0.91 at 2880x1692. At zooms 0.5 to 2 pixels move by at most 2 levels. At zoom 20 a fifth of them moves by
   more than 4, at most 29. A table of lattice gradients is not worth it: the density pass takes 0.23 ms.

**Not worth doing:** NGG culling (`RADV_PERFTEST=nggc`: 0.2-1.3 ms, at zoom 50 only), dropping cards wholly off screen
earlier in the vertex shader (0.5 ms at most), fewer vertices a card (a quad already runs the shader 4.0 times).

### The pass at zooms 4.9 to 19

At these zooms the art's fragment shader is the cost of the transparent pass, not its vertices (measured 2026-12-10;
KR-like 2.12, 4.92 and 5.71 ms at zooms 4.9, 12 and 19). At zoom 12, 2.2 ms come before the alpha test; the client
filter takes about 1.9 ms with the shadows, and KR shadows 1.3-1.5 ms. An EC item surface costs 3.3 ns a fragment
against 0.9 for other art.

- **An early alpha test is slower** (0.19 to 0.84 ms). A whole wave of 64 pixels must leave before anything is saved.
  Testing the item surfaces' alpha first costs 0.11-0.22 ms in KR-like.
- KR shadows through the hardware's bilinear filter save 0.16-0.19 ms but move pixels by a level: not taken.
- Taken: the EC and Classic lookups by shift and mask, with their power-of-two widths asserted (`ec_lookup_record`). The
  art shader went from 12,468 to 10,013 instructions, for 0 to 0.14 ms.

## Far zoom

At far zooms the EC land's cost was the stack cache's misses. A fragment that rebuilds its layer stack costs about three
times a cached one, and misses covered 34.9 % of the picture at zoom 4.9 and 89 % at zoom 50. Second comes the land page
atlas, which has one mip level: neighbouring pixels read texels far apart (5.8-8.9 ms at zoom 4.9 on 2026-12-07). A mip
chain would change the image and add a third to the atlas's memory.

**Beyond `EC_STACK_MAX_ZOOM` (20) every EC fragment draws its own material alone** (approved by the user, 2026-12-07).
3.5-3.9 % of the view changes at zoom 50 by more than 2 levels, and roads, streams and shores one tile wide get thinner.
Two traps:

- It must not take the uncached path's first pass, which blends eight neighbours and costs nearly as much as a rebuild.
- It must not go through the 17-layer scratch array. With `ec_terrain_single_cache` (2026-12-17) Trammel at zoom 50 went
  from 15.80 to 7.94 ms in Enhanced, 16.62 to 8.52 in KR-like and 19.34 to 9.95 in UOD-Painterly.

The cache stops at the same zoom and unpublishes its slots, because nothing checks them against the atlas out there.
Coming back in, each is checked before it is published again.

### Packed pages

Cache pages of 64 KiB (2026-12-09) took zoom 12 in Enhanced from 17.41 to 9.51 ms of GPU and zoom 19 from 23.21 to
10.34. They cost 0.13-0.49 ms at zooms 1 and 4.9, which the alpha bytes below won back. One page a chunk with the rest
uncached was turned down: 4.0-4.6 ms more at zoom 4.9, for the 9-11 dense chunks near the centre that overflow it. The
layout is in [ec_terrain_stack_cache.md](ec_terrain_stack_cache.md).

### Alpha bytes

A layer's alpha is a byte, not a 2-bit code (2026-12-10). The bytes compile to 1,440-1,530 more instructions and still
run faster, 0.12-0.41 ms a frame at zooms 1 and 4.9 and 0.21-0.32 ms at 12 and 19: decoding the codes was the cost.
Keeping the layers of a corner in one row of the page made no difference beyond noise and is not in.

## UOD-Painterly's land

What each effect costs, from probes that switch it off (2026-12-15, Britain, frame 11.38 ms, opaque pass 8.34,
transparent 2.16). The table is older than the baked grunge and the blur switched off, so those two rows are history;
use it to see which effects matter.

| Off | Key | Frame ms | Opaque pass | Transparent pass |
|---|---|---:|---:|---:|
| all of them | | -5.43 | -4.01 | -0.93 |
| grunge | `enable_grunge` | -1.40 | -1.01 | -0.35 |
| the art's fake normals | `enable_art_fake_normals` | -0.82 | -0.46 | -0.23 |
| blur | `enable_blur` | -0.59 | -0.78 | +0.05 |
| colour wash | `enable_kr_color_wash` | -0.52 | -0.34 | -0.11 |
| the land's bicubic normal | `normal_mode` 0 | -0.33 | -0.29 | 0 |
| fog | `enable_fog` | -0.31 | 0 | 0 |
| light decals | `light_decal_intensity` | -0.29 | -0.23 | 0 |
| post-process profile | `post_process_profile` | -0.29 | -0.16 | -0.07 |
| projected art shadows | `enable_art_projected_shadows` | -0.19 | 0 | -0.23 |
| relief shadow | `kr_land_relief_shadow_strength` | -0.18 | -0.17 | 0 |

Under about 0.15 ms is noise, and that is all that bent normals, transition grime, material contrast, gloom and shadow
mottle give (0 to 0.07 ms each). The savings do not add up. The next night, with the grunge baked and the blur off, in
perspective (Britain / the mountains): light decals 0.42 / 0.26 ms, relief 0.32 / 0.12, specular 0.22 / 0, mottle
0.17 / 0, rim and gloom nothing measurable.

**The grunge is a texture** (2026-12-15, accepted by the user): 1024² R8Unorm (`util_lib::image::grunge_field_image`),
repeating every 32 noise units, which is 582 and 157 tiles for UOD-Painterly's two layers. The frame went from 11.51 to
10.31 ms.

### Lighter overlays

The passes after the lead skip the blur, the sharpening and the bump (2026-12-15, accepted by the user): 0.53 ms less in
Britain, 0.46 in the mountains, 1.51 fullscreen. The user then preferred the land without any blur: `enable_blur` is 0
in every preset since 2026-12-15.

### Effects at zero strength

Noise is read only when its effect has a positive strength, and the land's grunge once a fragment, not once a pass
(2026-12-15): UOD-Painterly in Britain from 9.79 to 9.38 ms.

### What else was tried on the land

| Idea | Result |
|---|---|
| light the land once after the passes | the values live through the passes: 96 to 128 VGPRs, 10 to 8 waves; -0.14, +0.25 and -0.79 ms: not taken |
| wash noise, mottle and decals computed before the passes | KR-like 96 to 128 VGPRs, 0.4-0.65 ms slower: not taken |
| variation slots read once a pass | KR-like 128 VGPRs, +0.37 and +0.55 ms: not taken |
| overlays lit from the lead's ratio | KR-like 128 VGPRs, and pixels move by up to 154 levels: not taken |
| overlays lit once, together with the lead | slower in KR-like, Classic and Enhanced: not taken |
| one sampling loop over the base and the detail layers | more registers: not taken |
| a range test before the light decals | no gain (+0.14 and +0.29 ms): not taken |
| dropping the faintest variation taps | 0.03-0.29 ms, too little: not taken |
| the variation weight's power by multiplications (`land_variation_sharpen`) | -0.33 and -0.14 ms: in the code |

Five more were rejected on 2026-10-29, on an older land shader (KR-like at 1280 x 800, bridge and lava views):

| Idea | Result |
|---|---|
| a shortcut for cells whose 5 x 5 neighbours share one material | about 2 % and 5 %, but one-pixel differences around static edges, never explained |
| the slot lookup left out of height-only metadata reads | no change (53.3 against 53.1-53.9 fps at the bridge, 39.0-39.1 against 39.1-39.2 at the lava) |
| the normal left out for a single flat liquid layer | KR-like 7.32 to 6.98 ms and 9.81 to 9.42 (a swamp 4.89 to 3.62), but Classic 2.05 to 2.19 and 3.08 to 3.14, never explained |
| the weathering noise read once for all layers | 1.5 % and 3.4 %, for a large refactor |
| the stack's reconstruction, the cache's fallback, left out of the shader | far less code and scratch, yet under 1 % of the time |

**The land's normals cannot move to the vertices without a change of the picture.** `normals.wesl` takes the bicubic
normal at the fragment's fractional position and the bent normal's strength per cell (`floor(world_pos.xz)`), so normals
interpolated between vertices give neither. A denser vertex grid alone does not help: the displacement rounds to whole
cells, and the slopes would become steps.

### The shore seam's cost

The coarse land meshes find each pixel's point on the full-detail triangles (`land_full_detail_point`,
`land_full_detail_pixel_point`, 2e02fd30). It costs 0.41, 0.73 and 0.36 ms in Classic at zooms 4.9, 12 and 25, 0.8 ms at
zoom 50 (9-13 % of its GPU time), and 0.46 and 0.45 ms in Enhanced at zooms 4.9 and 25 (`noseam` probe, inexact, one
run, 2026-12-09). The pixel's triangle takes no registers and 1,170 instructions, and costs 0.13, 0.33 and 0.08 ms
(`nopixel`): pixel centres lie exactly on the triangles' edges at zooms 12 and 25, and no narrower band leaves those ties
out. The search's reaches and walk run in 8-19 % of the waves: 0.04-0.11 ms in Classic, 0.11-0.25 in Enhanced (`nowalk`).

- **Reusing its reads** (branch `parked/land-seam-read-reuse`): pixel-identical, 0.03-0.09 ms off Classic (three runs),
  but KR-like at zoom 12 was 0.6 ms slower.
- **Skipping level quads in the vertex stage** (branch `parked/land-level-quad-skip`): exact and gains nothing. KR-like at
  zoom 12 got 0.7 ms slower, and 8-cell quads cost 0.18 ms in Classic at zoom 25.
- **The full-detail mesh at more zooms**: 0.22, 0.89, 1.74 and 6.1 ms more in Classic at zooms 4.9, 6, 8 and 12, and up to
  26 ms in UOD-Painterly, for 1.5-2.5 times the vertices. It also changes 0.5-29 % of the pixels.
- **Not built, a min and max z per block**: it can save at most the walk's cost, since skipping level triangles changes
  0.01-5 % of the pixels.
- **Not built, level flags in a texture**: an R8Uint per atlas page, a texel per 2x2 cells, mipped, read once a vertex.
  Worth a try only if zoom 50 becomes GPU-bound.

### Faint layer tails

A layer whose alpha is under 1/32 is not drawn, and the rest is stretched linearly so that no step shows
(`EC_LAYER_ALPHA_MARGIN`, `ec_layer_alpha`; approved by the user 2026-12-16). In Britain and the mountains UOD-Painterly
gains 0.81 and 0.73 ms, KR-like 0.80 and 0.88, and fullscreen 2.45. Up to 0.46 % of the pixels move by more than 4
levels, at most 30.

### Registers and work once a fragment

Fewer registers mean more waves at once, and that is what paid in the land shader (2026-12-16): Classic went from 14 to
18 waves, Enhanced from 14 to 16, KR-like and UOD-Painterly from 10 to 14. The causes and cures are in
[shader_compile_progress.md](shader_compile_progress.md#the-land-pipelines-registers-again). The static lights are now
looked up once a fragment (`static_light_decal` in `compose_land`).

### The art's early depth test

The art's depth is made in the vertex stage and put in the clip position (`clip_with_depth_bound`, `art/depth.wesl`),
and the fragment entries carry `@early_depth_test(less_equal)` (2026-12-17). Hidden art is then not shaded. In Britain
by day Enhanced went from 3.43 to 3.14 ms, KR-like 5.04 to 4.47, UOD-Painterly 7.13 to 6.53. At zoom 50 it costs
0.04-0.11 ms a pass. The transparent pass still shades the opaque texels of its own cards.

Four things keep the picture as it was:

1. **Name the fused products.** The compiler fuses no multiply and add in what feeds an `@invariant` position, so the
   same formulas gave depths a last bit apart, and cards that tie changed places. The source says `fma` where it used to
   fuse.
2. **One depth for the light scene too.** It draws the statics again and keeps the texel whose depth equals the drawn
   one, so both use the same lines of the vertex stage. With two sources a glow could show over a static, unclipped.
3. **No early test within 48 units of a perspective camera** (`NEAR_PLANE_CUT_REACH`): there the art makes its own cut
   at the near plane.
4. **The bound covers every depth of the card.** The test `gpu_art_depth_bound_covers_its_depths_and_keeps_the_planes`
   (`depth_tests.rs`) checks it.

### Dyed statics that keep their undyed parts

A dyed Classic item takes the dye only on its grey texels, as in the client. The shader reads a mask of a bit a texel
(`static_hue_mask`, `art/main.wesl`) for each texel a pixel averages (`greyed_client_filtered`, `art/grey_filter.wesl`).
GPU cost with Classic art, after minus before (2026-12-23, 1fa0bd27):

| Style | All views, ms |
|---|---:|
| Classic | +0.045 ±0.021 |
| Enhanced | +0.050 ±0.021 |
| KR-like | +0.151 ±0.061 |
| UOD-Painterly | +0.178 ±0.078 |

The worst single view is KR-like at tents near 2520,650 on map 0, zoom 2.5: +0.250 ±0.075. With Enhanced art the cost
cannot be told from zero. About half of it is paid without any mask, probably for the longer shader (10,111 instructions
against 8,926, of which 967 are the mask's). A pipeline of its own for items without a mask would win back only
0.03-0.09 ms, so there is one shader. An item that is grey all over stores no mask (`static_grey_mask`,
`lib/udd-conv/src/textures/tex_art_cc.rs`). Taking the colour from the ordinary filter and one bit from the mask was
turned down: the picture changes where dyed and undyed texels meet, and the shader needs 80 VGPRs (12 waves).

Not timed: the bank at zoom 5, the perspective camera, fullscreen, night, battery, other GPUs.

**The art pixel shader has one spare register at 14 waves** (72 VGPRs, demand 71); a rise past it probably drops it to
12. Check every edit of `art/main.wesl`,
or of what it imports, with `shader_registers.py report --shader art --against dev`
([how](../../skills/renderer-profiling/SKILL.md#did-my-shader-edit-cost-registers)). The mask's code is the first place
to look for room.

## The materials' CPU work a frame

Changing a Bevy material prepares its bind group again and specializes everything it draws again: 0.33-1.00 ms for the
land (dev build). So values that change every frame stay out of materials.

### While the player moves

The land shader gets the `LAND_STATIC_LIGHT_MAX` best lights for the player's place. The body slides between cells, so
the choice is made in every frame of a step. An index makes it cheap, and a fixed order keeps the material unchanged
unless the chosen set changes (2026-12-11, below). CPU of the land material system, µs a frame, while walking:

| Case | Before | After |
|---|---:|---:|
| Classic, zoom 25 | 53.4 | 22.0-23.2 |
| Enhanced, zoom 12 (8,353 lights) | 213-222 | 58-60 |
| Enhanced, zoom 25 (27,025 lights) | 659-665 | 155 |

The land material changes 0.26-0.31 times a step instead of 2 to 4.4. Standing still, nothing is chosen again.

### The light index and the tile order

- **The index** (`LandStaticLightIndex`, `render/terrain/static_light_selection.rs`) keeps the lights in cells of 16
  tiles. A cell's bound is its strongest light at its nearest point to the player. The cells are visited best bound
  first, and the visit stops at the first whose bound is below the last chosen light's score. So it finds exactly what a
  full sort finds.
- **The tile order:** the uniform holds the chosen lights by tile, not by score. It then changes only when the set of
  lights changes, not when two of them swap places. The shader adds the lights up, so the order changes only the
  rounding.

Two more steps are exact but not measured: the lights in a storage buffer written in place, and each cell's lights
sorted by strength.

### The scene's frame values

The zoom, the client's view scale and the perspective camera's depth map are in one storage buffer (`SceneFrame`,
`SCENE_FRAME_BUFFER`, binding 119) that every land, art and ground material binds. It is written in place, so nothing is
prepared again. Zooming Classic from 1 to 12 and back, the median frame went from 6.99-7.12 to 5.88-5.92 ms; the GPU
pays 0.07 ms at most.

`sys_write_scene_frame` runs after the camera sizes its projection (`CameraUpdateSystems`) and before
`AssetEventSystems`, so the shaders see this frame's camera. Before, the land's view scale came a frame late, and the
art's zoom followed only in steps of 0.1, which drew EC item water on the wrong side of `SHORELINE_FILTER_ZOOM`.

### What still modifies a material

Zooming from 1 to 12 and back twice in Britain (2026-12-10), a material changed only on the first way out, each time
because the data it binds changed:

| At zoom | Material | System | Why |
|---|---|---|---|
| 1.85, 2.87 (Enhanced also 1.87, 3.27) | art | `sys_apply_pending_art_page_atlas_resizes`, through `bind_sprite_art_atlases` | an art atlas grows into a new image |
| 7.6-8.2, Enhanced only | land | `sync_texture` (`coverage/cache/runtime.rs`) | the stack cache grows its texture |
| 9.02, 10.16 | land | `sys_update_shared_land_material` | the tile atlas maps another page (`AtlasParams::page_to_layer`) |
| a frame after each of the land's | cave veil and backdrop | `sys_sync_cave_mouth_veil_material` | they are copies of the land's material |

A new image needs a new bind group, so only the page table could avoid this, in a storage buffer written in place.

## Method

The [renderer-profiling skill](../../skills/renderer-profiling/SKILL.md) has the tools and the rules. What this study
taught and the skill builds on:

- Two launches of one build differ by about 0.2 ms at zoom 1. Interleave builds; for less than that use
  `paired_timing.py`.
- Savings do not add up: without the land, the early depth test has nothing to reject behind the statics.
- Frames that all take 16.67 ms are waiting for the display. `MESA_VK_WSI_PRESENT_MODE=immediate` lifts that.
- Before b1fbe801 (2026-12-12) every `status` request hashed the art and stalled a far-zoom frame by 60-83 ms. Timings
  from before that date with a tool that polls `status` are skewed.
- `skills/renderer-profiling/scripts/cull_probes.py` makes copies of the assets in which one surface is not drawn: the
  land, the opaque art, the transparent art, the shadows, or all art. The difference to the unpatched copy is that
  surface's share of a pass.
