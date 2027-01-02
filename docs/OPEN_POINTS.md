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

## Wings under an eave or a porch's front row, with the roof clip on

Raised 2026-12-25: wings still passed through roofs. A creature under a roof's edge, an eave or a porch's front row, is
taller than that roof, and its flat picture cannot be cut by the roof without a cut edge showing somewhere. The choices,
with flips in uodynamapper-scratch/round-1224/wings/clips (branch `worktree-wf_f4988d9f-76f-2`, 62675b7c, not merged):

- **Outline rule (the branch):** a part above the roof's height goes unless its line of sight passes over that roof.
  Most of the wings beside the roof go, but in Enhanced, KR-like and UOD-Painterly some pieces stay with straight cuts
  in mid-air: past a house's corner, along a gable, beside a porch.
- **Full clip, as inside houses:** everything above the roof's height goes, wings included, and so does the top of a
  body in front of the wall below the eave, cut flat at the eave's height.
- **No clip under a roof's edge (dev):** the roof covers what lies behind it, and wings show past its edge, as the
  Classic clients draw them.
- **A wall rule, not tried:** a part above the roof's height stays only where a wall stands behind it. The pieces over
  open ground would go, and the cut would move to the wall's corner line.

## White Enhanced creatures

Raised 2027-01-02, with the evened light in the Enhanced creature frames
([ec_creature_light](agent_notes/ec_creature_light.md)). White animals such as the polar bear, the goats, the unicorns
and the winged lions turn light grey. The choices:

- **Leave them light grey (dev):** the calculation as approved on 2027-01-01.
- **Keep white paint white (branch `creature-white-paint`):** a paint without a colour and at least as light as a middle
  grey is evened towards white. The animals look white again without their burnt side. 72 bodies change in more than 1 %
  of their texels, and the Dread Horn leaves its approved picture (10.3 codes from it instead of 0.9). White wings
  flash more in two deaths, about as much as the client's: ethereal warrior 0.072 instead of 0.057, hiryu 0.054 instead
  of 0.035. Grey horse 226, wolf 25, serpent 91 and the ice creatures stay as they are.

## Recorded in TODO.md

- **VeryFast mobile encoding on DirectX 12:** whether Preferences hides VeryFast on DirectX 12 until a real DirectX 12
  GPU shows whether WARP alone draws its wrong blocks ([Platforms](TODO.md#platforms)).
- **Animated statics:** whether waterfalls and swamp ripples take their painted Enhanced pictures too
  ([Placed Objects](TODO.md#placed-objects-animated-statics-multis-items-and-mobiles)).
- **KR-like water and the draw order:** a KR water texture darker than the reference shots, and the draw order's small
  gaps ([Visual Fidelity](TODO.md#visual-fidelity)).
- **Classic art:** whether `tex_art_cc` is packed at the slower Fast BC7 profile, 5 MB larger with closer greys
  ([Packages, Streaming And Uploads](TODO.md#packages-streaming-and-uploads)).
- **Mobile outlines:** `mobile_outline_width` under SPAN 2x, `one_texel` or `follows_upscale`, and whether to bake the
  outline into the package, which needs a format flag ([Mobiles, Animation, Hues And
  Paperdoll](TODO.md#mobiles-animation-hues-and-paperdoll)).
