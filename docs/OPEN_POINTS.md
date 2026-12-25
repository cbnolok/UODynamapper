# Open Points

Questions waiting for the user's decision. Each entry says what is to be decided, what the choices are, and where the
evidence is. Once the user decides, the decision goes where it binds the work, in [TODO.md](TODO.md)'s decisions or the
note of its subject, and the entry leaves this page.

## A floor line at the plaster corners of stone-and-plaster houses

Raised 2026-12-24 at the small stone-and-plaster house, multi 0x0064, placed at 2096,790,0 on Trammel; its south-east
corner is the cell 2099,793. The user, 2026-12-25: not now, kept open.

- **What shows:** in Enhanced, KR-like and UOD-Painterly, a dark line one world pixel wide along the outer wall feet,
  widening into small wedges under the corner post. Classic shows nothing.
- **The cause is the KR art.** The plaster corner pieces 0x01FF (south-east post), 0x0200 and 0x0201 (south-west
  corner) end 1.7 to 2.3 Classic pixels above the cell's lower edge on their stubs. The edge floor pieces under them,
  0x04AE, 0x04AF and 0x04B1, reach the edge, and their dark trim board shows in the gap. Classic art reaches the edge.
  Other walls reach it too, such as grey brick 0x0033 and the timber walls 0x0132 to 0x013B, or end at most a third of a
  pixel short (0x0203, 0x0136, 0x0138), which leaves a hairline from about 3x zoom.
- **The renderer is not the cause.** The art windows equal the images' alpha bounds and are read as both clients read
  them ([world-art windows](client_research/world-art-windows/README.md)); the placement is the KR client's (test
  `enhanced_sprites_stand_where_the_clients_place_world_art`). A render at 4x zoom measured the gaps within a third of a
  pixel of what the art predicts. By the same rules the KR client draws the same line. None of the KR reference captures
  shows these pieces, so it is not confirmed in the client; a KR capture of one of those corners over its floor, such as
  a placed 0x0064 house, would confirm it.
- **The choices:**
  - keep the picture the client most likely draws;
  - extend the stubs of the three pieces by 3 to 4 source pixels in the KR delta package, so that they reach the cell
    edge as the other walls do. Only art data changes, no code.

## Recorded in TODO.md

- **VeryFast mobile encoding on DirectX 12:** whether Preferences hides VeryFast on DirectX 12 until a real DirectX 12
  GPU shows whether WARP alone draws its wrong blocks ([Platforms](TODO.md#platforms)).
- **Animated statics:** whether waterfalls and swamp ripples take their painted Enhanced pictures too
  ([Placed Objects](TODO.md#placed-objects-animated-statics-multis-items-and-mobiles)).
- **KR-like water and the draw order:** a KR water texture darker than the reference shots, and the draw order's small
  gaps ([Visual Fidelity](TODO.md#visual-fidelity)).
- **Lossless collections:** which collections stay lossless, as the paperdolls do
  ([Packages, Streaming And Uploads](TODO.md#packages-streaming-and-uploads)).
- **Mobile outlines:** `mobile_outline_width` under SPAN 2x, `one_texel` or `follows_upscale`, and whether to bake the
  outline into the package, which needs a format flag ([Mobiles, Animation, Hues And
  Paperdoll](TODO.md#mobiles-animation-hues-and-paperdoll)).
