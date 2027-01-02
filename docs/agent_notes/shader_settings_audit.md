# Shader settings audit: what each preset setting changes on screen

What the shader preset settings of `dynamapper/assets/defaults/shader_presets.toml` do not do, or do only under a
condition, and how to measure a setting again. What each one does is in its tooltip
(`dynamapper/src/ui/dialogs/shading/tips.rs`), one text per setting for both shading windows.

The audit was run on 2026-11-07 on dev `33242b90` and followed up on 2026-11-12. Its "KR" figures were taken on the
presets that are now UOD-Painterly's. Figures are **mean / 99th percentile / share of pixels over 4 levels**, or mean /
share where two are given, in the view where the change is largest.

## Settings that surprise

- **Classic reads two settings that look per-pixel only:** Sun Strength (`diffuse_strength`, 49 to 54 mean when zeroed)
  and bent normals (`enable_bent`, 2.0 to 2.3 mean).
- **Enhanced's per-pixel land shading never reads** `diffuse_wrap` (its light is a plain Lambert), the rim colour (its
  rim is white, a quarter of the strength) or the headroom reserve `grade_params.y` (it caps at a fixed 0.9). Its
  presets hold the neutral values 0, white and 0.
- **UOD-Painterly's specular is 0.001 to 0.003 on purpose.** Its sun (azimuth 315, elevation 60.5) stands behind the
  scene, so its mirror direction is the camera's for every flat tile (N·H 0.976) and any specular lays an even grey
  sheen over flat land. Each time of day keeps the largest value that stays under 1% of the pixels against off; 0.005
  already gives 3.4 / 13 / 30% (EC afternoon).
- **The land's view direction must come from Bevy's per-frame view uniform** (`world_view_direction`,
  `shaders/world/projection.wesl`): the camera's backward axis in orthographic, the camera's position in perspective. A
  camera position stored in the material is fixed when the material is built, and hid that sheen.
- **The rim is one function for Enhanced and UOD-Painterly** (`get_rim`, `land/lighting.wesl`). Its grazing is measured
  from flat ground: the plain 1 - N·V gives flat ground a rim of 0.12 at power 2.5, a sheen over all land (5.4 mean, 45%
  of the pixels). It keeps a weight of 0.2 in full sun, because under UOD-Painterly's sun the slopes turned away from
  the camera are the sunlit ones.
- **`blur_radius` has a floor of half a pixel** (`BLUR_RADIUS_MIN_PIXELS`, in the shader, the presets and the slider).
- **Texture Smoothness (`enable_linear_filtering`) reaches the land and the Enhanced item surfaces only.** Under the
  Pixel art filter it softens no more than the seams between the land's texels. The Enhanced liquids and the snow's bump
  and environment maps are filtered whatever it is, in every style (2027-01-01).
- **`gloom_params.y` keeps the gloom on land at z 0 or below** at its preset value; 0 means gloom at every height.
- **`enable_water_animation` keeps its live value on a preset switch.** The value in a slot matters only for the slot
  the program starts in.
- **A Render Style button overwrites `shading_mode` and `post_process_profile`,** so the values stored in a slot do not
  matter once a style has been picked.

## Kept on purpose although faint

| Setting | At the preset | Why it stays |
|---|---|---|
| `art_mottle_strength` | off | At its maximum of 1.5 it changes 2.0 to 6.0% of the pixels, but reads as dirt on the art: an opt-in for a rougher look. |
| `kr_land_shadow_mottle_strength` | 0.01 / 1 / 0% | The depth grows quadratically past 0.6, to 50% at 1.5, and reaches sunlit land: 3.7 to 6.0 / 11 to 17 / 30 to 64% at the slider's end. |
| `fill_ground_color` | 0.05 / 1 / 0% | Land faces up, so the ground's colour has almost no weight. It shows with a strong Soft Lighting fill, at night or in Enhanced per pixel. |
| `rim_color` | 0.09 to 0.18 / 2 to 3 / 0.1 to 0.5% | A thin tint on slopes turned away from the camera. Rim Power at 0.1 gives 1.9 to 3.8 / 8 to 17 / 18 to 40%. |
| `enable_kr_color_wash` | 0.71 to 1.14 / 2 to 3 / 0% | A slow colour drift. To make it show, raise its strength to 1.0 to 1.5. |
| `kr_color_wash_scale` | at most 1.54 / 3 / 0% between scales | Shows only once the wash is clearly visible. |

`sharpening_amount` is off in every preset and would be a strong control: at 0.5 it changes 56 to 64% of the pixels. The
art's Shadow Shape, Light Catch and Atmosphere Tint stay under the visibility line at the Classic presets' values (0.12,
0.08, 0.1) and are clear at UOD-Painterly's.

## Settings that act with one texture set only

The Render Style picks shader values, never textures, so an option must work with Classic (CC) and Enhanced (EC)
textures. These act with one set only, and their tooltips say so:

- Sun Strength and Terrain Ambient Light on water: EC liquid carries its own light and ignores both; CC water uses them.
- KR transition grime and KR material contrast skip EC liquid.
- The EC terrain transitions belong to EC land.

## Measuring a setting again

[`shader_settings_audit.py`](../../scripts/dev-helpers/renderer/shader_settings_audit.py) renders fixed views in every
style and time of day where a setting can act, once at the factory value and once neutralised, and reports the change.
It edits no rendering code: every variant is a value in the run's own copy of `settings/shaders/land.toml`, and one
launch holds up to four variants per style, one in each time-of-day slot.

1. Copy a build of the commit under test to `rig/bin/dynamapper` in the scratch folder. `SHADER_AUDIT_SCRATCH` names
   another scratch folder.
2. Run `plan`, `run`, `metrics`, `report` and `sheets`, in that order. The first run took 63 launches of about two
   minutes each; `run ID...` repeats some of them.
3. For values past the presets, use a scratch folder of its own and run `strong-plan` (`--settings a,b` limits it),
   `run`, `strong-metrics`, `strong-report` and `strong-sheets`. Values past a slider's end need a build whose slider
   helpers use `SliderClamping::Edits`, because the sliders clamp a value when they draw it.
4. To compare two builds, run the same `strong-plan` in two scratch folders, each with its own binary and a pinned copy
   of the assets in `assets/`, then `strong-compare BEFORE_FOLDER` in the later one.

**What the numbers mean.** The change of a pixel is its largest channel difference, 0 to 255. Each condition (a style
and a time of day) takes the worst of the views and falls in one of three classes:

| Class | Rule | Seen side by side |
|---|---|---|
| clear | 1% of the pixels or more change by more than 4 levels | yes |
| faint | under 1%, but a mean of 0.5 or more | on a large flat area only |
| below | under 1% and a mean under 0.5 | hardly, though a difference image shows it |

**What must be frozen.** Water animation and the fog's drift change with time, so they are off in every pair and
measured on their own. Everything else is deterministic: the same values in two launches gave identical frames but for 1
level on a few pixels. The views are 1024 x 768 at zoom 1, below the zoom at which blur, sharpening, bicubic and bent
normals switch off, and show no mobiles.
