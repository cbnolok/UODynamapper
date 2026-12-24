# Client Night Lighting, Static Shadows and Sun

What the KR and Enhanced clients do to light a scene, with their formulas and addresses, and how Dynamapper reproduces
it. Both clients run the same code for all of it, except the static shadows, which only KR draws:

- the night lighting composite, which darkens and tints the finished frame;
- the static shadows;
- the fixed terrain light.

KR-like and Enhanced take all three (Enhanced no static shadows). Classic and UOD-Painterly keep their own
`global_lighting`, sun and sprite shadows, but their nights and caves dim by the light level too: UOD-Painterly through
the same composite without the night map's blue, Classic by the Classic client's rule ([Classic night
lighting](#classic-night-lighting)).

The client evidence is the KR atmosphere research,
[`uokr_atmosphere.md`](../../client_research/ghidra-kr-atmosphere/results/uokr_atmosphere.md). Its sections are cited
below as §1, §4, P3.3 and P3.4, and the addresses are UOKR.exe's (2.58.0.6) unless marked otherwise. The research
scripts are in [`ghidra-kr-atmosphere/`](../../client_research/ghidra-kr-atmosphere/README.md), the reference
screenshots in [`docs/images/kr_reference/`](../../images/kr_reference/).

The comments in `dynamapper/assets/defaults/shader_presets.toml` and the tooltips in
`dynamapper/src/ui/dialogs/shading.rs` describe the same settings to the user: keep them in line with this page.

## Night lighting composite

Code:

- `dynamapper/src/render/lighting/client_night.rs`: its module comment gives the formulas with their client addresses,
  the constants and a Rust mirror of the maths with unit tests.
- `dynamapper/assets/shaders/world/effects/client_night_composite.wesl`.

The settings are `[<group>.<period>.client_lighting]` (`ClientNightLighting`). The World Scene window (F4) shows the
"Light Level", world state a server sets, with the Time of Day; Shading Controls shows "Night Overlay Strength" and
"Night Overlay Colour" under Whole scene. Next to them, "Local Lights" and its intensity slider are one setting per
style, `[<group>.local_lights]` (`ClientLocalLights`, see [Light sprites](#light-sprites)).

### Formula

The composite is one LDR pass over the finished frame (§1, `UOLightingPostProcessEffect::BuildCompositeQuad`
0x0041f5c0). Per channel, on the 8-bit (sRGB-encoded) values:

```text
out   = clamp(4 * (c * level + B * (1 - level)) * scene, 0, 1)
c     = 0.25 + 0.2 * (gamma - 0.5) = 0.25 at the client's default gamma 0.5   (CLIENT_AMBIENT_TERM)
level = 1 - L / 31                                                           (CLIENT_LIGHT_LEVEL_DIVISOR)
```

L is the server light level, capped at 30 (`MAX_CLIENT_LIGHT_LEVEL`).

- At L = 0 the formula is the identity. Neither the pass nor the light camera runs then, so a day frame is unchanged.
- At L > 0 the composite runs after tonemapping and fog and before FXAA and SMAA, on the PlayerCamera only.

### The light buffer B

B starts as the night map: `TerrainTexture.uop` entry 21, 256 x 256. Entry 22 is the night-sight map and entry 20 is a
day map the clients load but never sample.

The night map is sampled the way `UONightMapShader::SetupTextureStages` (0x00544600) does it: bilinear and wrapping, one
repeat every 26 world units on the camera plane, with square pixels, turned 45 degrees and anchored to the camera focus
P:

```text
u = (s_x + P_r) / 26,  v = (s_y + P_d) / 26
```

- s is the pixel's offset from the screen centre, in world units (s_y down).
- P_r = (x - z) / sqrt(2) and P_d = (x + z) / sqrt(2) are the focus along screen right and screen down, in our axes (x =
  UO x, z = UO y).
- The camera translation stands in for P, which only shifts the pattern by a constant (`night_map_placement`).

### Strength and colour

These two controls are Dynamapper's own: they change the night map N, not the lights.

```text
T  = N * overlay_color / NIGHT_MAP_MEAN
N' = clamp(luma(T) * (1 - overlay_strength) + T * overlay_strength, 0, 1)      (Rec. 709 luma)
```

- `NIGHT_MAP_MEAN` = (0.012604, 0.017285, 0.153818) is the measured mean of entry 21.
- With the default colour (the mean) and strength 1, N' = N, which is the client exactly.
- Strength 0 replaces the map by its luminance. Because the composite is affine in B, the night then dims by the same
  amount as in the client, without the blue tint.
- Strengths above 1 tint more strongly, up to `MAX_NIGHT_OVERLAY_STRENGTH` = 2.
- Another colour rescales the map's channels and keeps its cloud pattern.

### Light levels

`light_level` is a per-period setting in every group.

| Period | Default L | Why |
|---|---|---|
| morning, afternoon | 0 | The client's full day: the composite is the identity. |
| night | 12 | ServUO's and RunUO's `NightLevel`; the multiplier at L 12 is (0.63, 0.64, 0.85). The user chose it on 2026-11-18 over a moderate 10, (0.69, 0.70, 0.87): darker nights are preferred. |
| cave | 26 | ServUO's dungeon level; the multiplier at L 26 is (0.20, 0.22, 0.67). |

- **KR-like and Enhanced** have no `global_lighting`: the light level replaces it, `exposure` stays.
- **Classic and UOD-Painterly** keep `global_lighting` as their own brightness, 1.08 at night and in caves as in the
  afternoon, so that only the light level darkens them.
- **UOD-Painterly** takes the composite at `overlay_strength` 0, the night map's luminance, so its own grading and
  atmosphere tint colour the night. Its night and cave `exposure` is 1.3 times its afternoon's (1.24 and 1.076): at the
  afternoon's its nights came out 0.85 to 0.88 times as bright as KR-like's, each against its own afternoon; now they
  are within 0.03.
- **What is refused:** `validate_preset_lighting` (`settings/shader_presets.rs`) refuses a `global_lighting` in KR-like
  and Enhanced, a missing one in Classic and UOD-Painterly, overlay keys in Classic (its client has no night map) and
  missing ones elsewhere. A user's cached `land.toml` is normalised with a warning instead
  (`normalize_cached_preset_lighting`).

The unit tests check the research values at L 10 and L 26 within 0.0015.

### The KR client's purple nights

KR client night screenshots show blue-purple floors, slate roofs and plaster where KR-like's night keeps them
grey-brown. The cause is the shard's light level, not a client rule (2026-11-18):

- **The client applies the level and nothing else.** `OnGlobalLightLevel` (0x0056e8a0) → `UOAtmosphere::SetLightLevel`
  (0x0041eef0) → `UOLightingPostProcessEffect::SetLightLevel` (0x0041f2e0) → `BuildCompositeQuad` (0x0041f5c0): the
  level is clamped and stored, and the composite's only other terms are the gamma constant c and B. No tint, colour or
  region term (§1).
- **The composite fixes how blue a level is.** On a neutral grey the blue over red of the multiplier is 1.26 at L 10,
  1.35 at L 12, 1.94 at L 20 and 2.23 at L 22. The screenshots measure 2.04 to 2.11, which is about L 22; KR-like at L
  22 on the same place gives 2.00 (fixture `britain-slate-roofs-kr-night-level-22`).

A darker, bluer night is the `light_level` setting.

### Packaging

The atmosphere maps are entries 20, 21 and 22 of `TerrainTexture.uop`, stored in `tex_aux_ec.uddp` under the reserved
keys `0x80000000 | entry` as lossless RGBA8888 at native size ([UDDP_FORMATS.md](../UDDP_FORMATS.md), the `tex_aux_ec`
section). The KR and Enhanced clients carry byte-identical copies. The light textures lie there too, under the same
keys, and `tilemeta.uddp` carries each item's light (`metadata/item_lights.bin`). A package without the maps gives one
warning and a flat texel of `NIGHT_MAP_MEAN`.

### Light sprites

The client draws its light sprites into B, lerped one after the other over the night map (P3.3; the trace of both
clients is in [light_sprite_proposal.md](../../agent_notes/light_sprite_proposal.md)). KR-like, Enhanced and
UOD-Painterly draw the same sprites: `lighting/client_light_sprites.rs` collects them, `lighting/light_sprite_draw.rs`
draws them.

- **Which statics:** a static draws a sprite when its tileart shader block 3 names a light texture
  (`TileMetaPackage::item_light`). The LightSource flag plays no part: an item with the flag and no texture gets no
  light, as in the clients. A [placed light](#placed-lights) has no static and draws a sprite of its own.
- **Texture:** its `TerrainTexture.uop` entry in its own RGBA, uploaded as `Rgba8Unorm` (not sRGB, so B holds the
  client's 8-bit values), linear, clamped, no mips. No hue, even on a hued item; only a
  [placed light's](#placed-lights) hue tints its sprite. The 30 textures, all that `tex_aux_ec.uddp` holds, are the
  layers of one array; the five of 128 x 128 lie in the first corner of a 256 x 256 layer and the shader clamps its taps
  to them.
- **Quad:** the EC static billboard (right = screen right, up = world Y) at the static's base point, the client's (x +
  0.5, y + 1.5) at its z. The sprite window is the texture at K * light_scale world units per pixel (K = sqrt(2) / 66),
  its left edge 22 - W/2 pixels right of the base and its bottom edge at the base; then the light offsets move it, in
  world units along the camera's right (offset_x) and up (offset_y, which is 1/sqrt(2) of world Y). The placement
  follows the map position and the tileart alone, so it is the same under CC and EC art.
- **Centring (Dynamapper's):** `[<group>.local_lights] centre_on_items`, on in the bundled presets ("Centre Lights on
  Items"), moves each sprite in its upright plane so that its light shows where its item is drawn
  (`client_light_sprite_centred`). Off, the sprites keep the clients' placement.
  - The item is the opaque box of its Classic art, under both art sources. The light is the texture's centre, or its
    lamp or lit pane for textures 2, 3 and 4 (`light_texture_source_uv`).
  - Where the art shows a flame, the light goes on the flame, whatever the offsets (`art_flame_centroid`, which holds
    the colour thresholds).
  - Else, an item's own offsets keep the light, moved to the nearest point of the art box; the tileart's default offsets
    place nothing, and the light goes on the box's centre. The two are told apart by distance alone: own offsets keep
    the glow within 4.04 tiles of the cell, the defaults throw it 4.78 to 5.59 tiles away, and nothing lies between
    (`CLIENT_LIGHT_SPRITE_KEPT_PLACEMENT_REACH` = 4.5). Neither the tiledata flags nor the facing separate them.
- **Item light scale (Dynamapper's):** `dynamapper/assets/runtime_specs/lights/LightScale.kdl` (`lighting::light_scale`;
  a copy under `cache/runtime_specs/lights/` takes its place) multiplies chosen items' sprite size, and with it the
  light on the ground taken from it. The bundled file enlarges the lava 1.5 times. Classic draws every light as the
  client does.
- **Scan:** a sprite reaches up to about 27 world units across and its offsets up to 11.5, so the collector scans beyond
  the visible chunks by the largest reach of the loaded lights. It rescans when the visible chunks change and reads only
  blocks it has not read (`RenderClientLightSprites::blocks`); a change of the scan's key (map, centring, cover rule, z
  limit, drawn caves, art source and the like) reads them all again.
- **Drawing:** one entity draws every sprite, a mesh with a quad for each and a storage buffer of 48-byte records
  (`art/light_sprites.wesl`). The sprites blend over one another, so the records lie farthest from the camera first,
  ties in scan order; they are written again when a scan changes them or the camera turns. As one entity each, tens of
  thousands at zoom 50 cost 20 ms of CPU a frame at night, against 5 now.
- **Render target:** an offscreen HDR camera (`LightBufferCamera`, a child of the PlayerCamera, order -1, transparent
  clear) draws them on `LIGHT_BUFFER_LAYER` into an Rgba16Float image the size of the frame. Under the "uod" light cover
  it has no output of its own (`CameraOutputMode::Skip`): the world view draws them ([When they
  draw](#lights-under-a-roof-or-a-floor)). Render-world passes for the world view skip this camera (`gpu_picking`
  filters `Without<LightBufferCamera>`), and main-world camera queries filter `With<PlayerCamera>`.
- **Blending:** straight alpha, which leaves the lights lerped over black with their coverage in alpha. The composite
  then forms `B = L.rgb + N' * (1 - L.a)`.
- **When they show:** B is weighted by 1 - level, so the lights appear only through the composite and vanish by day, as
  in the client.
- **UOD-Painterly's glow (Dynamapper's):** after the composite the pass adds the light buffer over the frame once more
  in linear light: `scene + decode_srgb(L.rgb / L.a) * L.a * g` (`light_sprite_glow`). g is `(1 - d)^1.5`, capped at
  0.2, times the Static Light Decals setting (`static_lights::light_sprite_glow_strength`), with d the scene's dimming,
  its `global_lighting` times the composite's (`client_night::client_night_dimming`: 1 at L 0, about 0.65 at L 12, 0.25
  at L 26). So it shows only at night (about 0.032) and in caves (0.04).
- **Missing textures:** a `tex_aux_ec.uddp` packed against another tilemeta may lack one; Dynamapper warns once per
  texture and draws those lights without a sprite. Without the package it warns once and draws none.

**Light on the land and the statics.** The clients light them only through the composite: their sprites are unlit, and
their terrain has no light but the half-Lambert sun. The land light decals and the static local lights are Dynamapper's
own (Light/Static Interaction: 0 in the KR-like and Enhanced presets, 1.35 in UOD-Painterly's; the static local lights
also need `enable_static_art_local_lights`). `[<group>.local_lights] source`, one setting for every time of day, picks
what they read in these three styles:

- `"light_sprites"`, the default: each sprite lights the ground under its centre, sized like the light.mul masks (legacy
  pixels / 44) and coloured by its texture's alpha-weighted mean (`client_light_sprite_static_light`).
- `"light_mul"`: the statics with the LightSource flag, as Classic reads them, with `quality` as the light.mul id. It
  lights less overall, with fewer statics and smaller pools; an intensity of about 1.3 evens them out where both have a
  light.

They are added at any time of day, scaled by Light/Static Interaction times the source's own intensity
(`light_sprites_intensity` or `light_mul_intensity`, 0 to 4), before the composite darkens the scene. Each static takes
them at its quad's four corners (`static_local_light_corners` in `render/statics/statics_collect.rs`) and the shader
interpolates: one sample per static drew dark and light rectangles on lit floors and flat roofs. A flat static catches
them evenly, an upright one more towards its top.

Where the sprites may still differ from the client (U numbers:
[light_sprite_proposal.md](../../agent_notes/light_sprite_proposal.md#8-uncertain-points)):

- Overlapping lights blend in Bevy's transparent sort order, not the client's batch order (U4).
- The texture's v orientation is the EC statics' (row 0 at the top), which matters only for the asymmetric textures 2,
  3, 4 and 7 (U2).
- The large default offsets (-5, -4) of 378 EC items put their glow about 4 world units left of the item. Both binaries
  apply them literally (traced again on 2026-11-12), so Dynamapper does with `centre_on_items` off. Enhanced client
  night screenshots (2026-11-13) show every glow at its emitter, but none they show can be tied to a (-5, -4) item, so
  they neither confirm nor refute the shift (U1).

### Classic night lighting

Classic dims as the Classic 2D client does (client 7.0.102.3, traced in Ghidra; the addresses are that client.exe's).
The client keeps a darkness d per pixel of a light buffer, 0 to 31:

- **The level.** The 0x4F packet's handler (0x00465600) stores the server light level L (0x007893f4) when it is below
  31. The buffer starts at `d = clamp(L - P, 0, 31)`, P the personal light level (0x007893f8; Dynamapper has no player,
  so 0).
- **The lights.** Each light takes its light.mul value v off the darkness under it, `d = max(0, d - v)`, per channel on
  the coloured path (0x00448c80, the per-graphic colours 0x00448ea0 and 0x00448ff0) or on one value (0x00458a40, d
  clamped to 0..31).
- **Negative values.** light.mul's values are signed bytes, -31 to 31 in the shipped file; 31 of its 55 lights hold
  negative pixels. The client reads them signed and subtracts them as they are, so a negative one deepens the darkness
  under it (0x00448c80, the switch's default, `max(0, d - v)` on each channel). The coloured lights (0x00457f70's switch
  on the light's colour: 0x00449240 for colour 0x1e and its siblings) subtract a colour table entry indexed by the
  signed value (0x00449240: `table[v]` off red, `table[v] >> 1` off green, the table at 0x00707480); a negative value
  indexes before the table, into the one before it (0x00707400, whose last entries are 31), so those pixels brighten
  instead.
- **Dark lights.** Six shapes darken more than they light, their values summing below zero: 31 to 36, which ServUO
  names `DarkSouthEast`, `DarkSouth`, `DarkNorthWest`, `DarkSouthEast2`, `DarkEast` and `DarkCircle300`, each
  "Negative light" (`Server/Item.cs`, `enum LightType`). Measured in the 2024 light.mul (`world_lights.uddp`): 31 and
  34 are one 225 x 225 shape (values -17 to 1), 32 and 35 one 175 x 175 shape a pixel apart (-17 to 1: 18,785 pixels of
  1, the rest -3 to -17), 33 is 225 x 225, 36 a 300 x 300 disc (-19 to 3, 35 pixels of 3). Each fills the rest of its
  rectangle with 1, never 0. The 25 other shapes with negative pixels hold at most a few hundred -3 and -5 at their
  edges among thousands of lighting ones. No tiledata light source has 31 to 36 as its light id (its quality), so no
  static darkens: they come from a server, whose item packet carries the item's light byte (ServUO
  `Server/Network/Packets.cs`, `(byte)item.Light` after the z), which the client takes as the emitter's light id (the
  item's byte +0x72 in 0x00457f70; the packet's path to it is not traced). In Dynamapper they come from placed lights
  alone.
- **The dark lights' rectangle.** Their 1s take a step off the darkness over the whole rectangle: at night (L 12) the
  darkness has a lighter rectangle around it, 21/32 of the day against 20/32 outside (5 %). ClassicUO keeps the 1s,
  and turns the negative values into lighting ones (`LightsLoader`: `~v & 0x1F` for a value above 0x1F, below), so
  its dark lights light.
- **By day.** The light pass has no level gate: 0x00457f70 starts the darkness at `L - P`, 0 by day, and runs the light
  loop at 0 as at any level; its caller 0x0045bb10 (from 0x0045bb90, once per dirty rectangle, from 0x0056af25) skips
  it only while the drawing is suspended (0x00789404, set by 0x0045bf60 and cleared by 0x0045bf80 once the object lists
  are walked). So a dark light darkens by day too, its centre's 17 leaving 15/32 of the day; the 1s then change nothing.
  Read from the code, not seen in a client capture.
- **The frame.** Each 5-bit channel c of the frame becomes `floor(c * (32 - d) / 32)` (the table at 0x00788fd8, built by
  0x004571b0). So the world is multiplied by `(32 - L) / 32`: 20/32 at night (L 12), 6/32 in a dungeon (L 26), unchanged
  by day, and a light brings its pool back towards the day's brightness, never past it.

ClassicUO does the same (`IsometricLevel = (32 - Overall) / 32`, the lights added into a target the world is multiplied
by). Dynamapper reproduces it in the same composite pass with `rule` = `CLASSIC_RULE`
(`ClientNightCompositeUniform::classic`):

```text
out = scene * clamp((32 - L) / 32 + lights.rgb * 31 / 32, 0, 1)      (classic_composite; on the 8-bit values)
```

- **The lights.** light.mul's quads (`lighting/static_lights.rs`) draw on `LIGHT_BUFFER_LAYER` into the light buffer
  with additive blending, their texture `Rgba8Snorm` so the values reach the buffer unchanged and signed. A positive v
  arrives as `(v << 3 | v >> 2) / 255`, about v / 31, so `lights.rgb * 31 / 32` is the client's v / 32 within one 8-bit
  step. A negative v is white v / 31 whatever the light's colour, and takes from the buffer. Overlapping lights add up,
  as the client subtracts each one. A dark light (`light_darkens`: its values sum below zero) draws its darkening
  pixels alone (`drawn_light_intensities`): its 1s are left out, and with them the lighter rectangle. Nor does it
  light the land or the statics around it through Light/Static Interaction (`StaticLightInstance::lights_around`),
  which gave it the default warm light colour before. Their colours are the hue or ClassicUO's light shader colour.
  The Static Light Decals setting scales them (1, the client, in the presets).
- **Size and placement.** The client copies each light's image into its light buffer at its pixel size on the screen,
  unmirrored, centred 21 pixels below its cell's top vertex at its z, about the cell's centre (0x00457f70: the rect is
  the lightidx width and height, from x - w/2 and y + 43 - h/2 - 22). Dynamapper's quad faces the camera at the cell's
  centre at its z, with the screen's right and up as its axes, so one tile width of the image (44 pixels) is √2 world
  units across and √(2/3) up (`STATIC_LIGHT_BILLBOARD_WORLD_PER_TILE`). Against a Classic client screenshot in Deceit
  (fixture `deceit-wall-torches-classic-light-level-16`) the pools centre within 2 pixels and span within 3.
- **Covered lights.** The light cover rules clip or hide them; under `"uod"` they draw deferred into the light buffer
  after the light scene, as the light sprites do (`LightClipMode::Deferred`).
- **By day** (L 0) the pass and the light buffer camera do not run, and a Classic day frame is unchanged: a dark light
  shows at night and in caves only.
- **The presets** keep the afternoon's light colour, tint, ambient and sun at night and in caves, so the client's rule
  alone sets the darkness. Measured: unlit ground at 0.623 to 0.633 of the afternoon at L 12 (the rule: 20/32 = 0.625),
  and at 0.185 to 0.188 at L 26 (6/32 = 0.1875).

Not reproduced, by choice or for want of data:

- the client's DarkNights option (0x00affd44), which starts the darkness at 30 when L is 12 or more;
- the 5-bit quantisation of the frame and the darkness;
- the coloured lights' reading of their colour table at a negative light.mul value, which brightens the pixels the white
  lights darken: a client bug. Their negative values darken as the white lights' do. ClassicUO turns the deeper negative
  values into bright ones for every light (`!val & 0x1F`);
- the personal light level, which has no source without a player;
- the dark lights' lighter rectangle, their 1s: a defect of the data, which the user reported as a glitch
  (2026-12-24);
- the dark lights' darkening by day, where the pass does not run.

### Lights under a roof or a floor

**The clients** draw their light sprites with no depth test, but cull the sprite of a covered light first (traced
2026-11-13):

- **No depth test.** KR `UOObjectComponentLighting::BuildLightBatch` 0x00438ee0 builds the batch's `NiZBufferProperty`
  with flags 0xf (0x00438f72) and clears z test and z write (bit 0 and bit 1: `AND word [EAX+0x18], 0xfffc` at
  0x00438f7e). The Enhanced client's lighting component does the same at 0x00449bfe (in 0x00449b80, after the property's
  constructor 0x0041a470, vtable 0x00c9e06c). `UOLightingPostProcessEffect::Render` (KR 0x0041fe50, Enhanced 0x0042a360)
  draws the night map, then begins the light target group with clear mode 4, `CLEAR_ZBUFFER` (KR
  `FUN_004122e0(param_1[0x9b], 4)`, the renderer's `BeginUsingRenderTargetGroup`; Enhanced at 0x0042a582), and draws the
  light list (+0x134) into it. The scene's depth is not bound: a sprite that is drawn shows over whatever covers its
  emitter.
- **Gathering.** Every object with a lighting component (component type 3) builds its batch: the static chunk build (KR
  `StaticChunkBuildRequest_Execute` 0x004580c0 → 0x00458160) calls `BuildLightBatch` for each such static
  unconditionally, and the dynamic items, multis and mobiles do through 0x0055c750, 0x0056a6d0 and 0x0056c3f0 (Enhanced:
  0x00449b80 from 0x005af590, 0x005b6be0, 0x005bbe30, 0x005db6f0, `InitFromDefinition` 0x005bdac0). The batch goes into
  the one light render group (KR 0x00c931b4, the type-5 slot of the per-type groups at 0x00c931a0; Enhanced 0x00e32e3c),
  which the render loop draws whole.
- **The cull.** Right after attaching the batch, `BuildLightBatch` calls the component's second vtable's slot 0 (KR
  vtable 0x00b52244, slot 0x004391d0, with the current cut; Enhanced vtable 0x00c9fe18, slot 0x00449f60), which sets or
  clears the batch's `APP_CULLED` flag (`+0xac` bit 0). KR calls it again for every light when the cut changes
  (0x0043c7d0 → 0x0043c770, over the component list at 0x00c0ead8). It reads the objects of the cell (x + 1, y + 1)
  through the facet's cell query (KR 0x0058a300, Enhanced 0x005df710: the cell's statics, then its dynamic items and
  multi parts), the same cover cell as ClassicUO, with no flag test on them.
  - **Enhanced** (0x00449f60): the light is culled when its own item is not drawn (0x0044ee40: its z at or above the z
    limit at 0x00dba01c, or a Roof, while a limit is set, whose vtable +0xd8 test fails), or when a drawn object of the
    cover cell sits in a higher band: `(z - land_z + 140) / 20`, both from the land z of the light's cell (0x005dcd50),
    truncated toward zero. The limit is 0x80 (none) unless something stands over the player at least 15 z above it
    (0x0044f090, a ClassicUO-like max z).
  - **KR** (0x004391d0, traced 2026-11-14): the same test on its 16 height layers. Each object's layer (0x0043c8a0, its
    position through vtable +0x28 → 0x0043c950) is `clamp((z - land_z + 140) / 20, 0, 15)` (0x0043c5b0,
    `(ecx + 0x8c) / 0x14` clamped to 0 and 0xf), with `land_z` the land z of the object's own cell: the light's from its
    cell, a cover object's from the cover cell (x + 1, y + 1; the query 0x0058a300 takes EAX = x + 1, EDI = y + 1 at
    0x00439294 and 0x004392a1). That land z is byte +0x10 of the cell's 0x54-byte record (0x00587e50), which
    `UOFacet::BuildChunkFromSector` 0x0058d890 fills with the cell's averaged corners, ClassicUO's AverageZ:
    `(top + bottom) / 2` when the top-bottom difference is not larger than the left-right one, else `(left + right) / 2`
    (0x00587ad0 computes the same live); +0xc is the cell's own z. While a cell is not loaded 0x0043c950 falls back to
    the player's z. The Enhanced client reads the raw z (0x005dcd50, +0xc of its 0x58-byte record) instead; its average,
    minimum and maximum (0x005dce80, 0x005dcf80, 0x005dd060) are not used there.
  - **KR's cut** (`DAT_00c0a534`, 16 at start by 0x0043be20): `BuildLightBatch` reads it (0x0043901d) and slot 0 culls a
    light whose layer is above it, and does not count a cover object whose layer is above it: a light is culled when
    `layer(light) > cut`, or a cover-cell object has `layer(light) < layer(object) <= cut`. The per-frame scene update
    0x00459ae0, when the player's x, y or z changed, sets the cut to `0x0043c9f0(player)`: 0x0043c350 looks for a
    ceiling, a static of the player's cell more than 14 z above the player (below the lowest one found, from 0x7f)
    without flags 0x20004 and not a Roof unless a Surface, or a Roof more than 14 z above the player in the cell (x + 1,
    y + 1); with one the cut is the player's own layer (0x0043c950 at the player's position; the ceiling's z is not
    used), else 16. When the cut changes it stores it (+0x4c) and calls 0x0043c7d0, which sets the cut, culls the
    scene's layer groups above it (12 object types × 16 groups at 0x00c92ea0 to 0x00c931a0) and re-culls every light
    (0x0043c770: slot 0 over the component list at 0x00c0ead8, under the critical section 0x00c933c8). Nothing re-culls
    the lights while the cut stays the same; a new batch is culled when it is built. 0x00459ae0 also culls the group at
    0x00c931a0, the land (type 0, built by `TerrainChunkBuildRequest_Execute` 0x004589e1, never filed by layer), while
    the player stands below the average land z of the player's cell (0x00587ad0), under the viewer's flag +0x50, which
    its constructor 0x00459360 sets to 1 and nothing found clears: in a cave all land goes and the cave's statics stand
    on black. The layer groups take the statics and dynamic items (0x00458160 → 0x0043c8a0, groups 0x0043d3a0,
    0x0043d2c0, 0x0043d070) and the multis (0x0056a6d0, all but one sprite kind, filed in the unlayered group
    0x00c931b0); the mobiles are unlayered (0x0056c3f0). There is no roof flag in the cut: a roof goes only with its
    layer (traced 2026-11-14).
- So in a ten-storey tower seen from outside, each floor's lights are culled by the floor above them in their cover
  cell, and only the top floor's (and those on outer walls facing the camera) glow; inside, the floors above the player
  are cut with their lights.
- **How it differs from ClassicUO's.** ClassicUO counts statics at least 5 z above the light that are not Transparent.
  The clients count any object, Transparent too, by 20-z bands above the land: a cover 20 z or more above always culls,
  one 1 to 19 z above only across a band boundary. On map 1, of 51,177 lights ClassicUO hides 5,579 and the Enhanced
  client 5,193, 5,166 of them the same.
- **How KR's differs from the Enhanced client's**, without a cut: KR averages the land z of the light's cell, so mostly
  mushrooms on slopes and windows at a shore change side. The windows at Britain 1407,1594 to 1407,1609 (z 50) are
  lifted by it into the layer of the pavers at 70 in front, and KR draws their glow over the roof above them. The clamp
  joins everything at 160 z or more above the land into the top layer, where nothing covers.

**ClassicUO** (a Classic reference, `GameScene.cs` and `GameSceneDrawingSorting.cs` of the read-only copy, line numbers
as of 2026-11-13): lights go into a 2D target, added with no depth test, but `GameScene.AddLight` (line 402) does not
add a light when the cell (x + 1, y + 1), the diagonal neighbour in front of the emitter, holds a static or multi that
is not tiledata Transparent, is `AllowedToDraw`, and has `z >= emitter z + 5` and `z < _maxZ`. Only drawn objects add
lights: a static at or above `_maxZ`, or a roof while `_noDrawRoofs`, fades out and is skipped before `AddLight` (lines
833 to 900).

**Dynamapper** handles covered lights in all four styles by the rule each style's preset group picks (shader window:
Lights under Roofs): `light_cover = "uod"` (the default in all four), `"classicuo"` or `"clients"`. The rules act on the
light sprites of KR-like, Enhanced and UOD-Painterly (and the light on the ground taken from them) and on the light.mul
decals of Classic. `"classicuo"` and `"clients"` hide a whole light (`lighting/light_cover.rs`,
`static_light_is_hidden`); `"uod"` clips each glow per pixel.

- `"uod"` is Dynamapper's own rule, made for what the clients get wrong: their glows show through the floors and roofs
  that cover them, or a whole room's light goes with the cell in front of it, and with it the light a doorway or a
  window lets out. A light goes only with its item (at or above the view's z limit). Each glow is clipped to the statics
  its light reaches (`lighting/light_scene.rs`):
  - **The light scene.** After the opaque pass, the art's opaque and transparent batches draw again into an `Rgba16Uint`
    image the size of the view (`render_light_scene`, `light_scene.wesl`), with the opaque pass's depth bound: the
    fragment whose depth is the one drawn at its pixel writes the cell, the z and the class of its static. The land, the
    mobiles and anything else that is not a static leave 0. Each fragment tests its depth first and samples the atlas
    only when it matches.
    - The class comes from the tile flags (`static_light_class_flags`): a wall (Wall), a solid block (Impassable), or a
      height static (anything else, and every Surface, Roof, Foliage, Transparent or Translucent static).
    - On a wall or a block the z is the height of the point of its face under the pixel. The faces are the cell's
      **south** edge on the card's left half and its **east** edge on the right: UO's wall art stands on its cell's
      south and east edges, and a sconce hangs on it from the cell in front. Taken on the west and north edges, halos
      stop at the sconce's column.
    - The top of a wall or a block, its cap, is a floor at z + tiledata height. The face's height cannot tell the cap,
      which lies behind the face's plane and reads above the top by up to the view line's rise across a cell
      (`light_scene_cell_rise`, 11 z under the default camera). So a pixel no higher than that is on the cap when the
      art still covers the point that height under it (one more atlas tap). A point higher than that, on art taller than
      its static such as a bookcase, stays a face.
  - **The clip** (`light_clip.wesl`, `light_clip_reaches`; the light's cell, z and ceiling ride in the glow's tag,
    `light_clip_tag`). The ceiling is the lowest floor or roof (Surface or Roof, not Transparent or NoDraw) at least
    `LIGHT_COVER_MIN_RISE` (5) z above the light in its own cell or its cover cell, below the z limit
    (`static_light_ceiling_z`). A glow lights:
    - the land, always;
    - a height static, a wall's cap among them, below 5 z above the light;
    - a wall or block from 5 z under the ceiling down, on the faces turned toward the light: the south face by the
      lights on its row or south of it, the east face by those on its column or east of it. A light on the run's own
      line (a window, a torch set in the wall) lights the face on both sides.
    - The clip reads the texels `LIGHT_CLIP_EDGE_REACH` (2) pixels to each side too and lights a pixel only when the
      light reaches all five: a filtered static's faded edge writes no depth, so the light scene holds what lies behind
      it, which let the glow through a roof in a grid of seams.
  - **What that looks like.** A glow stops at the floor above it and at the camera-facing side of the walls between it
    and the camera, but goes on over the ground on both sides of a wall: a room's light reaches the street through its
    door, and under an eave the light stays while the roof takes none of its glow.
  - **When they draw.** The light.mul decals draw in the world view's transparent pass after the light scene, with no
    depth test: the clip stands in for it. The light sprites belong to the light buffer camera, which renders before the
    world view; so the world view clears the light buffer and draws them into it once the light scene is done
    (`render_deferred_light_sprites`), before the composite reads it. The light scene runs only while a clipped glow is
    drawn.
  - **Draw only each batch's first item.** The passes that redraw phase items themselves (the deferred pass, the light
    scene, the static pixel query) walk the phase as Bevy's `SortedRenderPhase::render_range` does
    (`transparent_order::drawn_batches`): the first item covers the `batch_range.len()` items from it. Bevy keeps sorted
    items from frame to frame and writes the batch range and the indirect parameters index into the first item alone.
    The others hold values of an earlier frame: drawing them redrew mesh instances up to some 550 times a frame, and an
    old index can lie past the end of this frame's indirect buffer, which wgpu refuses and Bevy quits on.
  - **Why this way.** The clip needs, per pixel, what the glow lands on. The scene's depth alone gives a world position,
    not the static it belongs to nor its cell, so a wall's face or a floor's height above the light cannot be told from
    it. Looking the statics up per glow fragment would repeat the lookup under every overlapping glow; one redraw writes
    it once per pixel, and each glow reads one texel. A shadow map per light would cost a pass per light (982 lights at
    zoom 6 in Britain). The light scene took 0.8 to 1.0 ms at zoom 1 and 1.9 to 2.4 ms at zoom 6 (Britain at night, 1280
    x 800, 2026-11-14).
- `"classicuo"` is ClassicUO's rule (`light_is_hidden`): a light is hidden when its cover cell holds a static that is
  neither Transparent nor NoDraw, at least 5 z above the light and below the view's z limit. The lights under an eave go
  too, as in ClassicUO.
- `"clients"` is the rule of the client the style follows (`LightCoverRule::of_style`):
  - Enhanced and Classic take the Enhanced client's (`client_light_is_hidden`), with the land z read from the map
    package (`z_view::PackageLand`).
  - KR-like and UOD-Painterly take KR's (`kr_light_is_hidden`), layers clamped to 0 to `KR_LIGHT_TOP_LAYER` (15) and
    counted from averaged land z.
  - Both also hide a light under a floor or roof of the cover cell at least 5 z above it (`floor_covers_light`). The
    clients let such a floor through when it shares the light's band; their glow over the floor is a bug Dynamapper does
    not reproduce (user, 2026-11-14).

What the rules have in common:

- **The light's own cell never counts**, so its own wall, the item it sits on and a roof over its own cell do not cover
  it. In the two hiding rules a light on a north or west wall (its front cell inside the building) goes when the
  building has a roof; one on a south or east wall stays unless a roof or eave runs over the cell in front of it.
- **The z limit.** A static that the view's z limit stops drawing no longer covers, and a light at or above the limit
  goes with its item (`world/z_view.rs`; `NO_Z_VIEW_LIMIT` while it is off). With `show_only_player_floor` the floor
  right above the player therefore covers nothing, while the lights of the floors below stay covered by the player's
  floor. No rule reads `hide_roofs`.
- **KR's cut.** KR-like and UOD-Painterly follow it with `player_floor_rule = "kr"` (the default) and
  `show_only_player_floor` on (`compute_kr_z_view_cut`). Dynamapper counts every object's layer from the averaged land z
  of the **player's** cell, so the cut is one z for the whole view (`kr_layer_cut_z`), and the light covers take it as
  their limit. KR counts each object from its own cell's land and so drops whole walls where a building stands on uneven
  land (the west wall of the Britain house at 1409,1596): that is KR's bug, not its look (user, 2026-11-14). Roofs alone
  keep KR's own count (`kr_roof_is_hidden`), which matched the KR client's screenshots on all 3997 roof tiles of seven
  views, against 2999 with the single cut.
- **Placed objects** (`world::placed`) light and cover as statics do, items and the parts of multis alike
  (`block_objects`, `PlacedCover`). A part the client never draws (`MultiPart::drawn`) lights and covers only with
  `show_hidden_multi_parts`.
- **Placed lights** have no tiles, so they cover nothing; they are covered as statics' lights are
  ([Placed lights](#placed-lights)).
- **Map statics are never multis**, whatever their graphic: the maps hold thousands of ordinary items at 0x4000 and
  above (map 0: 3706, map 1: 9469, map 5: 168922). 0x4000 marked a multi only in the legacy 0x1A WorldItem packet
  (ServUO's `WorldItem`, ClassicUO's `PacketHandlers.UpdateItem`), which Dynamapper does not support; ServUO's
  `TileMatrix.ReadStaticBlock` and ModernUO read the statics as plain items. A multi is drawn only once a source places
  it by its multi id (`PlacedKind::Multi`), as a server's 0xF3 objects of type 2 will.
- **Caves drawn over the map** (`world_rendering.caves`): a light in a drawn cave cell takes the limit a player standing
  on that cave floor gets, floor + 16 (`CaveMap::light_max_z`), so the land and rock above the cave do not cover it.
- **The player in a cave** (`show_only_player_floor`): a light of the cave's statics takes the limit of its cell's
  floors + 20 (`CAVE_LEVEL_HEIGHT`); a light of a static not drawn goes; one outside the cave takes the view's limit
  (`CavesRes::light_view`).
  - With `cave_surroundings = "dimmed"` the world outside keeps 0.3 of its brightness and 0.6 of its colour
    (`CAVE_OUTSIDE_SHADE`, `CAVE_OUTSIDE_SATURATION` in `art/depth.wesl`). The lights outside take the colour loss but
    not the shade (`cave_outside_desaturated`): they draw into the light buffer, which multiplies a scene darkened
    already, so the shade would darken their pools twice.
  - With `"black"` every light outside the cave goes.
- **The static local lights** are not clipped; they read the lights that are left, all of them with `"uod"`. Their
  falloff weighs world Y by 1.8 (`static_local_light_rgba` and the land shader), so a roof 20 z above a light is about
  3.3 world units from it, outside most lights' radius.

### Placed lights

`PlacedKind::Light`: a light.mul id, a hue, an intensity, and optionally a light texture and scale, from a scene file's
`lights` rows or the control socket's `place_light`. The scans read them from the store's per-block index
(`PlacedObjects::lights_in`) with the block's statics; the caves read them as a mobile, with no floor and no height.

- **Classic** draws each as the light of a light source static of its light.mul id on its cell and z
  (`ScannedLight::placed`, of graphic `PLACED_LIGHT_GRAPHIC`, which has no ClassicUO light colour), at the shape's own
  size. The hue colours it as a static's. The intensity multiplies its alpha in `LIGHT_INTENSITY_STEPS` (16) steps a
  unit, one material a step and texture.
- **KR-like, Enhanced and UOD-Painterly** draw a light sprite: the row's texture and scale, or the light id's from
  `assets/runtime_specs/lights/LightIdSprites.kdl` (`lighting::light_id_sprites`, strict, read at startup; a copy under
  `cache/runtime_specs/lights/` takes its place). The 24 ids that items use take the texture and scale most of their
  items have in the EC tileart. The 31 others take the generic glow (texture 1) at the light.mul shape's width over light
  1's, or a window beam (3 or 4) at its width over light 40's. An id the file does not list draws no sprite. The light
  goes over the cell's centre whatever `centre_on_items` says (`placed_light_sprite_quad`), as a placed light has no
  tileart offsets to keep.
- **Hue and intensity are Dynamapper's:** the clients never tint or scale their light textures. The tint is each texel's
  brightest channel times the hue's colour, read from `hues.uddp` near its brightest (`static_lights::light_hue_rgb`). An
  intensity below 1 blends the sprite in at that fraction of its alpha; above 1 it multiplies the colour and lifts the
  same night (`art/light_sprites.wesl`). The light on the ground takes both (`client_light_sprite_static_light`).
- **Dark lights** (31 to 36, `dark=true` in LightIdSprites.kdl) darken here too. The clients have nothing for them:
  the Enhanced and KR clients light through the tileart's light textures alone (colour and alpha, lerped over the night
  map, so no sprite takes the night below its ambient term), and no EC or KR data names these ids. Their sprite is their
  light.mul shape (`light_sprite_draw::dark_light_shape_rgba`, keyed `DARK_LIGHT_SHAPE_KEYS | id` among the light
  textures): white, each pixel's alpha its darkening over 31, the 1s left out, at scale 1.5, which draws a light.mul
  pixel the size of a Classic art pixel, the size Classic draws it. Drawn in `DARK_LIGHT_TINT` -1 with the sprites'
  straight alpha, it lerps the light buffer towards -1: over the night map `B = N' (1 - a) - a`, and over a light
  beneath it, it takes that light first. The composite reads B below zero as a deeper night (`client_composite`,
  `effects/client_night_composite.wesl`): `level' = max(level + min(B, 0), 0)` and `max(B, 0)` in place of B, the
  same as before wherever B is 0 or more. A 31st below zero is a light level more, as each of Classic's darkening steps
  is one: the darkest 17 at L 12 darkens as L 29 with no light. Dark sprites give the ground no local light
  (`static_lights` leaves them out, light sprites or light.mul as the source) and UOD-Painterly no glow (its glow clamps
  the colour at 0). Their tint is -1 whatever the hue; an intensity below 1 fades them, above 1 darkens them more. The
  light texture layers grow to 300 pixels, light 36's side, from the generic glow's 256.
- **Scan:** it reaches as far as the largest sprite of the placed lights on the map shown
  (`placed_light_sprite_reach_blocks`, found again at each revision of the store), so none pops in at the view's edge.
- **Static art local lights** (`enable_static_art_local_lights`, off by default) bake each static's light from the
  lights' places (`static_light_signature`), so a light's edit rebuilds every visible chunk, as a walk does. Measured
  2026-12-24 (Classic, Britain, zoom 1, a lamp placed): 42 chunks within 0.28 s, the longest frame 23.5 ms against about
  17; with the setting off only the 3 chunks the lamp's art touches. Hashing only the shapes in use would leave the baked
  glow where the light was.

## KR static shadows

Code:

- `dynamapper/assets/shaders/world/art/client_shadow.wesl`: the quad formulas and constants with their addresses;
- the `PASS_MODE_CLIENT_SHADOW` branches in `art/main.wesl`;
- `client_shadow_flags` and `client_shadow_ground_z` in `render/statics/statics_collect.rs`;
- the material specialisation in `render/statics/statics_draw.rs`;
- the composite term in `render/lighting/client_night.rs`.

The setting is `client_shadows`, shown in the dialog as "Client Shadows" under Standard art; it is the client's Show
Shadows option. It is required in the `kr` group and refused in every other group, so only KR-like has these shadows.

- In KR-like they replace the sprite shadow shape, contact and projected shadows. Those settings stay at 0 there and are
  greyed out in the dialog.
- UOD-Painterly keeps its own shadows.
- Enhanced has no static shadows, because the Enhanced client's shadow placement is unreferenced (P3.1).

### Who casts

Following P3.4 (the placement at 0x00440e50, gated on `showShadows`), casters are the upright billboards, meaning
statics, items and foliage, whose tileart flags have none of these:

- Surface 0x200;
- Roof 0x10000000;
- Rotated 0x400000000 (bit 34);
- NoShadow 0x1000000000 (bit 36).

Notes on the flags and the casters:

- **Bit 14:** KR tests its 32-bit bit 14, which is EC's Rotated. Our tilemeta stores the EC layout
  (`lib/udd-assets/src/metadata/tilemeta.rs`, decoded by `lib/uocf/src/enhanced/metadata/tileart.rs`), where bit 14
  decodes as `ArticleA`, so Dynamapper tests Rotated itself and ignores bit 14. NoShadow comes from EC; KR has no such
  flag.
- **Walls:** tileart Wall (0x10) takes the client's wall branch.
- **Mobiles:** the client gives mobiles a separate 0.5 black quad. Dynamapper's mobiles cast the same shadow as the
  statics (`CLIENT_SHADOW_FLAG_CASTS` in `render/mobiles/draw.rs`), from the ground they stand on (height 0).

### Geometry and axis mapping

The client shadow is a black copy of the caster's sprite, a hair behind it on the camera plane, rotated by θ about a
pivot on the ground below the caster. It works in camera-plane units, with r to the right and u up, relative to the
pivot P' = P - h Zu (camera up):

```text
r0 = the sprite's left edge, W its width; u0 = its bottom edge + h Zu, u1 = u0 + its height
Rot(r, u) = (r cos θ + u sin θ, u cos θ - r sin θ)
TL = Rot(r0, u1), TR = TL + (W, 0)
h == 0: BL = (r0, u0), BR = (r0 + W, u0)       otherwise BL = Rot(r0, u0), BR = Rot(r0 + W, u0)
wall:   u0 and u1 drop by 1.05, and every corner moves by the client's world (X -1, Z +1): one tile west and one tile north
```

The client's world Z is -UO y (`UOSprite::PlaceSprite` 0x004422b0 sets the base point's Z to -(y + 1.5)), so the wall
shift is UO (x - 1, y - 1), our world (-1, 0, -1). On screen that is one tile straight up, 1.412 units, of which the
1.05 drop takes back all but 0.36. Along the view it puts the quad two diagonal steps further back (see the z test
below). Read as +UO y, the shift lays each wall's shadow over its own lower neighbours, a sawtooth of shadow edges down
every wall face.

Constants:

| Constant | Value | Source |
|---|---|---|
| θ | π/16 (11.25 degrees) | 0x00b87170 |
| Zu | 0.12856454 world units per UO z (4 classic pixels on screen) | 0x00b86f38 |
| ε (how far behind the caster) | 1e-4 | 0x00b42f48 |
| wall drop | 1.05 | 0x00b8716c |

The height is h = z - G. G is the land z under the caster, or the top of a Surface or Bridge item in the same cell
within 4 z units below the caster (`CLIENT_SHADOW_GROUND_REACH_Z`). The land z comes from the map package
(`z_view::PackageLand`), whether or not the cell's map block is loaded, as it does for the light covers. Two cases are
assumptions:

- a Bridge top is taken as z + height;
- off the map, G = z.

**Axis mapping.** The client's camera space is Gamebryo's: X is the view direction, Y up and Z right. Ours is Bevy's: x
right (`BILLBOARD_RIGHT_XZ`, world (1, 0, -1) / sqrt 2), y up, and -z the view direction. So:

```text
client (X, Y, Z) = our (-view z, view y, view x),   r = view x,  u = view y
```

The client's units are ours along the screen: one tile is one world unit, and a 44-pixel diamond is sqrt 2 units wide.

Our orthographic projection stretches view y on screen, so that the classic 44 x 44 diamond matches. The maths therefore
runs in square screen units, `u_screen = u_view / pixel_aspect` with
`pixel_aspect = (clip_from_view[0][0] * viewport.z) / (clip_from_view[1][1] * viewport.w)`, and converts back
afterwards. The sprite's card rectangle (`local_min`, `local_max`) stands in for the client's K x pixel rectangle.

### Shadow buffer S in the frame's alpha

The client draws its shadows into a separate buffer S: black, with the sprite's alpha, multiplied together. Dynamapper
keeps S in the alpha channel of the main colour target (Rgba8UnormSrgb, cleared to 1). Tonemapping and the fog pass both
keep alpha.

The shared shadow material switches to `PASS_MODE_CLIENT_SHADOW` while `client_shadows` is on. Its specialisation
(`ArtSpriteMaterialKey`) sets:

- the write mask to alpha only;
- the alpha blend to `{Zero, OneMinusSrcAlpha, Add}`, so each shadow texel does `S = S * (1 - a)`;
- no depth writes and no depth bias.

It keeps the scene depth test, which is GreaterEqual under reverse-Z.

The composite reads S first, before the night maths, because the client runs its shadow effect before its lighting
effect:

```text
scene' = scene * clamp(S + 1 - s, 0, 1),   s = 0.25   (CLIENT_SHADOW_INTENSITY, 0x00c4a024; the ctor's 0.4 at 0x0043f740 is overwritten)
```

The pass runs while L > 0 or the shadows are on, and writes alpha 1. A shadow darkens by at most 0.25, and overlapping
shadows floor at 0.75 instead of stacking.

Keeping S in alpha has three limits, all different from a separate buffer:

- **Masked sprites:** a masked sprite drawn over a shadow writes alpha of at least 0.5, which `clamp(S + 0.75)` reads as
  no shadow. So it lifts the shadow off itself, which is also what the client's depth test gives for a sprite in front.
- **Translucent sprites:** a translucent sprite blends S partly back towards 1.
- **Partly transparent casters:** only S below 0.25 darkens. A caster texel with alpha under 0.75 leaves no mark. This
  follows from the client's formula, not from storing S in alpha.

### The z test

The client tests each shadow quad against the scene depth at ε behind the caster's plane. Dynamapper's sprites write a
logical priority depth, not their rasterised depth, so a raster depth would not compare correctly against them. The
shadow therefore takes its caster's own logical depth (`client_shadow_logical_view_z`, [the draw
order](DEPTH_SCALE_AND_KR_CLIENT.md#the-rule)): the caster's anchor, row and priority z, one tie level behind the caster
(`CLIENT_SHADOW_TIE_LEVEL_OFFSET`).

This is our reading of the client's ε: the shadow lands only on what is drawn behind the caster's plane, and the caster
hides its own shadow.

The client's view direction is V = (-0.0354, 0.9988, 0.0353) in its world (the camera rotation
`Rz(-π/2) Rx(0.001 - π/4) Rz(-0.05)`, 0x0045ae50, whose right and up columns are the R and U of the grunge research,
P3.6). A sprite's base point is (x + 0.5, 0, -(y + 1.5)) + z Zu U, and V . U = 0, so the base point alone gives -0.0354
(x + y). The sprite component (0x00435120) then adds a bias along V to every corner (descriptor +0x60..+0x68, read by
`BuildSpriteBatch` 0x004454c0):

```text
depth = -0.0354 (x + y) - 0.001 A - 1e-5 B            (0x00b4f310 = -0.001, 0x00b86de8 = 1e-5)
A     = z + 128 + (height > 0) + (flag 0x8000 and not +0xd0) - Background     UOObject vfunc +0xdc, 0x00561c00
B     = UOObject +0x70                                                        vfunc +0xe4, 0x00561c70; an ordinal, not identified
```

A is the classic draw priority, the one `resolve_priority_z_units` follows, so the client's depth does carry the z: one
diagonal step weighs 35.4 priority units, one z unit 1/35 of a step. The component writes the same bias into its
shadow's descriptor (0x004353e4..0x004353ea, after the placement call at 0x004353cd; the refresh path 0x00435630 does
the same at 0x00435760..0x0043576a), and the placement adds ε along V. **The shadow sorts at its caster's priority
depth, ε behind:** the bias is computed from the caster, not from the ground under it. Terrain takes a matching bias per
vertex (0x00448de0, from `BuildTerrainMesh` 0x0044b7f0): -0.001 (z' + 127) + 2e-5, with z' the lower of the cell's own
corner and its south corner, about one priority unit behind a sprite standing at the same z.

What differs is the weight of a row. In Dynamapper the nearer row always wins over any height; the client weighs a
diagonal step as 35.4 priority units. So a high caster's shadow reaches a little less far forward onto low receivers
than in the client ([Shadow reach](DEPTH_SCALE_AND_KR_CLIENT.md#shadow-reach), which also says why the caster's z must
stay in the depth).

**Stencil.** The shadow's +0x38 = 0x41 (bit 6) selects, in 0x00440a50, a cached `NiStencilProperty` with test ALWAYS,
reference 1, pass REPLACE (0x00c933f0; ZERO for Roof or Bridge casters, 0x00c93410); mobiles' shadows take the same
(0x00425180). Ordinary sprites test GREATER against reference 0xff and INCREMENT (0x00c933e8; ZERO for Roof or Bridge,
0x00c93414), and the circle of transparency (`UOStencilEffect`, 0x00416db0 and 0x00417480) writes 0xff where it cuts
through, so the sprites it covers fail. That is the stencil's whole role: an ALWAYS test never rejects a shadow
fragment, so it plays no part in which receivers take a shadow. Dynamapper has no circle of transparency and no stencil
state to reproduce.

The wall shift (client world X -1, Z +1) changes the depth by V . (-1, 0, 1) = +0.0707, two diagonal steps further back,
so the shadow's priority point moves with it: a wall's shadow sorts as if cast from the cell one tile west and one tile
north (`client_shadow_logical_offset`), and its neighbours along the wall, one step back, stay in front of it.

### Filtering

The shadow descriptor's +0x38 is 0x41 (set at the end of the placement 0x00440e50). `UOSprite::BuildSpriteBatch`
0x004454c0 gives the sprite map BILERP unless bit 2 of that field is set, so the client samples every shadow bilinear,
whatever the caster's own filter. Dynamapper's shadow pass therefore takes the client filter
(`client_filtered_atlas_rect`) in every preset.

Because of the 11.25 degree lean and the orthographic view, most of a shadow lies behind its caster. The visible parts
are slivers to the right of trees and darker bands beside walls, as in the reference screenshots (for example
`6490.jpg`).

## Sun direction

Both clients shade the terrain per vertex with one fixed light (§4, `UOTerrain::BuildTerrainMesh` 0x0044b7f0):

```text
g = (N . D + 1) / 2,   D = (0, -0.7071, -0.7071)   (KR 0x00c0f3b8, Enhanced 0x00dc18b8)
```

KR-like and Enhanced reproduce this with `terrain_shading_model` 1 (`client_vertex_terrain_shade` in
`world/land/normals.wesl`) under the sun at azimuth 180 and elevation 45, from the south. The sun is
`[<group>.<period>.sun]`, `SunAngles`, and `CLIENT_SUN` in `settings/shader_presets.rs`.

The direction comes from `UOTerrain::ComputeVertexNormal` (0x004488a0), which builds N from cross products of triangle
edges. Ghidra's output shows which axis each term belongs to:

- **Edge vectors:** the decompile multiplies height differences by position differences. N[2] pairs height differences
  with the column differences, so the column is x. N[0] pairs them with the differences of `-row` and `1 - row`, so z =
  -row.
- **Height axis:** the heights are `-z * 0.12856454`, that is negated, with 0x00b86f14 = -0.0.
- **Flat ground:** N = (0, -1, 0), which points up in that frame. The world mesh uses the same x = column and z = -row
  with y = +height, a mirror of this frame in y only.
- **Light direction:** D therefore points towards the light. Its y component of -0.7071 points up, and its z component
  of -0.7071 points to increasing rows, which is UO south.

So the light comes from the south, 45 degrees above the horizon, and slopes facing the viewer are the brightest.

§4 of the research read D as pointing towards UO north; this derivation replaces it. Screenshots do not settle the
question (KR-like at azimuth 0 and 180 differs only subtly on the test slopes); the decompile does.
