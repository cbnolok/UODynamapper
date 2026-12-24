# Static light masks and visibility

Why placed lights may not show, and which control scales what. Only Classic draws the `light.mul` masks, from
`world_lights.uddp`. KR-like, Enhanced and UOD-Painterly draw the clients' light sprites, from `tex_aux_ec.uddp`
([client night lighting](../dev_wiki/rendering/CLIENT_NIGHT_LIGHTING_AND_SHADOWS.md#light-sprites)).

## No lights at all

- Without `world_lights.uddp` in the package folder Classic has no lights, even with `enable_static_lights` on, and
  neither has any style whose `[<group>.local_lights]` takes `source = "light_mul"` for the light on land and statics.
  The startup log names the missing package.
- Without `tex_aux_ec.uddp` the other three styles draw no light sprites; the log warns once.
- Rebuild the package from the Classic `light.mul` and `lightidx.mul`:
  `udd-cli pack pack-lights --zstd --ccdir <classic-client> --output <data-dir>/world_lights.uddp`.
- It stores signed intensities since 2026-11-16; older packages of RGBA masks do not load. The build of that day has 55
  masks, 366527 bytes, SHA-256 `a2da05d3453afeaede6979bbf32ced224cd110b4089031b645531b04f9022223`.
- A tile lights when it has the flag `0x00800000` and its `quality` names a mask slot that exists. Several windows near
  `(2518,561)` name mask 255, which has none: they are dark in the data.

`cargo run -p udd-conv-cli --example inspect_static_lights -- --packages <data-dir> --x 2507 --y 560` lists the placed
lights and whether their masks are there. Good test light: the lantern 2594 at `(2507,560,12)` on map 0, mask 2.

## What each control scales

| Setting | Effect |
|---|---|
| `enable_static_lights` | Collects the lights. Off: no lights, no sprites, no light on land or art |
| `static_light_decal_visibility` | Classic: its masks in the light buffer. UOD-Painterly: the sprites' glow over the frame. KR-like and Enhanced: nothing |
| `light_decal_intensity` | The light that land and statics receive, times the style's `local_lights` intensity |
| `enable_static_art_local_lights` | Whether statics receive that light at all |
| `art_highlight_strength` | Ordinary highlights of the art, which must not depend on `light_decal_intensity` |

The last two lines were once coupled, so raising the local lights brightened unlit walls everywhere. The test
`local_light_intensity_preserves_unlit_art_and_scales_collected_light` (ignored by default, needs a GPU) guards it.
