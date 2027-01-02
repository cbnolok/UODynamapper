# The light painted into Enhanced creatures

Why the packer evens the light in the Enhanced creature frames, what the calculation was checked against, and what was
tried and dropped. For the switches and the exception table see
[ASSET_PIPELINE](../dev_wiki/ASSET_PIPELINE.md#the-light-of-enhanced-creatures). How each step works is in the module
comments of `lib/udd-conv/src/animation/creature_light/`.

## Decisions

- **The user's complaint (2026-12-31):** the different light and contrast between the parts of a body is what hurts the
  Classic look of the Enhanced creatures most. The first idea was normal maps.
- **Approved 2027-01-01:** the evened light is baked into the frames by the packer, for every render style, and shown in
  clips before it replaces the installed package.
- **Left to us by the user on 2027-01-02, and decided so:** white paint stays white, and the titan keeps the client's
  light, because the evening turns its metal shoulder plates into clay.
- **Not approved, only proposed:** a strength per style, which needs a map in the package that leads back to the
  client's light, and soft shade between the limbs from a depth network.

## Why it is baked into the frames

- **A map over repaired frames cannot do it.** A burnt texel's pattern is lost once the texel is stored at full
  brightness, and a quarter-size map cannot bring it back. Pattern on the dragon's burnt skin, in L\*: client 6.8,
  repaired 4.8, repaired with a map 4.1, baked 6.5.
- **Normal maps do not even the light.** With the geometry switched off the same method scores the same (7.4 against
  7.5 uneven L\*; client 11.7, Classic 5.5). Normals help only a moving light: a quarter-size map halves the error
  of a lamp passing by, and only on evened frames.
- **In-betweens, 2x frames, the outline and sharpening need nothing:** they read the evened frame.

## What is usual: the clips of standing and walking

The evening compares each patch of skin with how bright that paint usually is on the body. Which frames say so matters:

- **All actions alike** turned the dragon's peach back olive-brown. With raised wings or lying dead it shows the same
  skin in other light. Those frames fill the gap between its light and its dark patches in the table, and the two are
  then taken for one paint.
- **Only standing and walking** gives the approved picture, but cloudy light patches move over the open wings when the
  dragon attacks or dies: wing skin that the table does not know jumps between two usual brightnesses.
- **What ships:** the other actions count 0.05 in the table of brightness, and the body's height comes from the usual
  clips. Mean distance from the approved calculation over 56 bodies: 4.0 codes with all actions alike, 1.1 now; dragon
  10.6 and 3.0. No body is farther from it than before.
- **Flicker is no worse than the client's.** A first measure said that the dragon changes more from frame to frame
  (walking 0.039 against 0.022, in OKLab lightness). It followed only blocks that stay calm in the client's light, so
  the client's moving glints were left out. Followed in both pictures, the evened frames flash less in all 19 clips
  measured: dragon walking away 0.029 against 0.039, attacking from behind 0.046 against 0.080.

## Dropped

- **The colour of burnt skin from the KR client.** Of 320 bodies more than 5 % burnt, 148 have no KR body and 122 the
  same render, as burnt. 29 would gain, for a second client read at pack time.
- **Burnt skin from other frames of the creature.** Even with a perfect skin map it gains little (5.1 to 4.1 dE2000),
  and no practical way to find the skin beats the repair. Only averaging the repaired colours with the nearest frames
  helps, and that ships.
- **Ready-made neural models for evenly lit colour.** None beat the calculation. Two small networks trained on rendered
  bodies were better on such bodies and worse on real burnt skin.
- **Less colour for everything.** At equal lightness both clients are as colourful; Enhanced has five times as many
  bright texels (21.6 % against 4.6 %). Evening and the small darkening remove most of that.
- **Lines between the limbs from brightness or normals.** They look like cracks in the skin. Depth finds the edges:
  on standing frames 81 % right with Depth Anything 3 Mono Large, 14 % with brightness; walking, 74 % and 19 %.

## Known weak spots

- **White creatures needed a rule of their own.** Most of a white body lies in some shade, so its usual brightness is a
  light grey, and the polar bear 213, the goats 88 and 209, the unicorns 122 and 1407 and the winged lions 1553 and 1573
  turned grey. A paint without a colour, and at least as light as a middle grey, is now evened towards white. 72 bodies
  change by it in more than 1 % of their texels. The price: the Dread Horn 257 is 10.3 codes from its approved picture
  instead of 0.9, and white wings flash more in two deaths, about as much as the client's (ethereal warrior 0.072
  instead of 0.057, hiryu 0.054 instead of 0.035).
- **Grey creatures stay as grey as the client paints them:** horse 226, wolf 25, serpent 91.
- **The wyvern's back ridge** stays olive, and the wings of dragon 1409 turn from orange to brown-orange. The approved
  calculation does the same to the wyvern.
- **The young rotworm 286** keeps a salmon back.
- **The dragon's back**, seen walking away, turns from salmon to sand in frame 4 of 10. `MIN_BURNT_CHANNELS` 1 cures it.
- **Metal and shine go with the light:** the titan's shoulder plates would look like clay, so it keeps the client's.
- **Most creatures get darker**, not only less burnt: ogre, skeleton, lich and orc gain little and are harder to see at
  night. `darken=false` or `light=false` in the table gives one of them its light back; a
  [blend](#what-each-value-does) would give back a part.
- **Riders keep the client's light**, as all people do, and stand out more from their evened mounts.
- **Creatures of air, fire or glow** have no surface for light to fall on. Those found are left out in the table; new
  client bodies have to be looked at.

## What each value does

Measured 2027-01-02 on every standing and walking frame of 16 bodies (1, 2, 9, 50, 59, 62, 76, 180, 213, 220, 226, 231,
243, 257, 286, 1409), with the calculation of that day. It is the basis of the [table of values per
creature](../TODO.md#one-table-for-the-enhanced-creature-adjustments) that is planned. *Change* is the mean difference
from what ships, in codes of 255, and behind the stroke the mean of each body's 95 % value. For comparison, the client's
own frames differ by 25.1 / 69.1, with a mean L\* of 54.5 against 46.0 and a flicker of 2.3 against 1.5 (change of L\*
from frame to frame, followed along the motion).

| Value, what ships | Tried | Change | What one sees |
|---|---|---|---|
| **blend, new:** 1 is the evened brightness, 0 the client's, on the repaired colours | 0.75; 0.5; 0.25 | 5.7 / 15; 11.6 / 31; 17.8 / 48 | form, brightness and glints come back evenly; 0.25 is close to the client's hard light |
| `DARKENING` 0.28 | 0; 0.14; 0.5 | 16.6 / 21; 7.9 / 10; 10.8 / 14 | the exposure only: 0 is lighter but as flat, 0.5 murky |
| `WHITE_PAINT` from 0.35 | from 0.20; off | 5.6 / 20; 4.2 / 8 | at 0.20 llama, horse, skeleton and ettin come close to the client's white; off, white bodies turn grey |
| `SHADE_LEFT` 0.4 | 0; 0.7; 1 | 5.3 / 18; 3.7 / 12; 7.1 / 22 | 0 is a flat cut-out, 1 leaves dirty rims on white bodies |
| `fill` on | off | 1.5 / 5 | off, white-blue blotches on the young rotworm and the wyvern's ridge |
| `MAX_LN_ABOVE_WHITE` 0.8 | 0.4; 1.4 | 0.9 / 3; 0.2 / 1 | at 0.4 the young rotworm's back is cream instead of pink, but the dragon turns sandy |
| `EVENING_STRENGTH` 0.9 | 0; 0.45; 1 | 10.2 / 29; 5.0 / 14; 1.1 / 3 | on ogre and titan hardly visible from 0.45 on, but 12 codes on the polar bear; at 0 white bodies turn grey |
| `DARKENING_FROM`, `DARKENING_FULL` | from 0.45; full 0.65 | 2.8 / 3; 4.2 / 5 | which bodies are darkened |
| `MIN_BURNT_CHANNELS` 2 | 1 | 0.6 on dragon 59, 0.4 or less on the others | cures the dragon's sand-coloured frame: largest step of hue 1.6 degrees instead of 4.5 (client 3.6) |

The patches' reach and brightness edge and the blur of the surface change the picture by 2 to 5 codes, but no creature
was found that needs another value. A smaller reach or edge brings back the client's light with more flicker; the blur
only softens or sharpens scales and fur. The other constants change it by 4.4 codes or less.

Best values found, with `MIN_BURNT_CHANNELS` 1; L\* and flicker as client / ships / best:

| Body | Values | L\* | Flicker | What one sees |
|---|---|---|---|---|
| titan 76 | blend 0.5 | 44 / 32 / 38 | 3.4 / 1.4 / 2.2 | the plates read as metal and the body is calmer than the client's. *Ships* is the evened titan here, although the table leaves it out (`light=false`) |
| ogre 1 | blend 0.5 | 42 / 31 / 36 | 2.6 / 1.5 / 1.9 | muscles and brightness return |
| ettin 2 | blend 0.5 | 42 / 32 / 37 | 3.4 / 2.0 / 2.6 | pale skin instead of grey |
| skeleton 50 | blend 0.4 | 56 / 44 / 51 | 2.2 / 1.7 / 2.0 | light bone instead of grey |
| llama 220 | white from 0.25, blend 0.75 | 53 / 42 / 49 | 1.8 / 1.0 / 1.6 | white neck and face, at the cost of most of the calm; blend 0.5 alone is calmer and a little greyer |
| horse 226 | blend 0.5 | 49 / 38 / 43 | 1.8 / 1.2 / 1.5 | a light grey coat; a flat patch stays on the back |
| wyvern 62 | blend 0.5 | 54 / 41 / 47 | 3.7 / 2.1 / 2.8 | the ridge is straw to cream, with an olive tint in its shade |
| polar bear 213 | blend 0.5, shade left 0.6 | 80 / 81 / 79 | 1.8 / 1.2 / 1.6 | flank and legs regain form; the back stays flat, as the client burnt it |
| dragon 59 | blend 0.75 | 50 / 40 / 42 | 2.3 / 1.9 / 1.8 | the sand-coloured frame is gone |

**Blend cuts off channels.** A burnt texel's repaired colour is strong, so at the client's brightness its highest
channel ends above 1. At 0.5 that is 16.8 % of the texels of snow elemental 163, 5.0 % of dragon 59, 2.3 % of cow 231
and 0.4 % or less of the other five measured. The pictures behind the table were made without a limit.

Not looked at: attack and death, night, the game itself, and BC7. The sheets, the figures of every body and the trial
code are in `uodynamapper-scratch/notes/creature-values/`.

## If a neural model is approved

Only the calculation is approved. The models are run and compared with the skill
[creature-light-models](../../skills/creature-light-models/SKILL.md). This is how ready-made maps would come in, so that
one creature can take a model and the others stay.

- **The packer never runs a network.** It reads maps of one byte a texel, `light-ratio`: the logarithm of evened light
  over painted light, in steps of 1/64, 128 being none. Normals and evenly lit colour both come down to it. The packer
  takes from the map only how it differs from its own result, smoothed, without the frame's mean, and times `share` (0
  to 1). Without the mean the map cannot make the brightness of the whole body flicker; single patches still can.
- **The file names them:** `model "stable-normal" package="light_ratio_stable_normal.uddp" recipe="..."` once, then
  `body 9 { light "stable-normal" share=0.5; }`. `recipe` is a hash over the model's revision, the SHA-256 of its weight
  files and its settings. The folder is an option of the packer, never a path in the file.
- **A map belongs to one client frame:** frames body and source frame index, checked by `source_frame_digest`
  (`lib/udd-assets/src/animation/mobile_strides.rs`), so another client version is noticed. It covers the whole frame
  before the trim. Full size costs about 4.4 MB a body packed; it is an input of the packer and is not shipped.
- **Missing maps:** if one frame of a body has none, the whole body takes the calculation, with a warning. Mixed, its
  clips would flicker. An unknown model, a missing package or another recipe is an error.
- **Needed first:** an export of whole frames with their digests from the client folder. Exported from our package, the
  frames would already be evened.
- **Soft shade between the limbs** from a depth network would be a node of its own after `darkening`, with maps of its
  own.
- **Candidates for the evening,** on six bodies with a known right answer (uneven L\*, slow part / all): calculation
  3.77 / 6.95, StableNormal alone 3.89 / 7.60 and flickering as much as the client, SuperMat 5.31 / 8.11, the
  calculation half of the way to StableNormal 3.44 / 6.65, better on five of the six. Marigold V2 was never run: it
  needs a large GPU.

## Cost

Full packs of 2027-01-02 on 20 threads of the laptop, charger on, nothing else running, from the older Enhanced client
(351 evened bodies, 246,662 frames): 1,144 s with the evening and 233 s without, 914 s of it the evening itself. The
package is 2,037 MB against 2,046 MB. The renderer does nothing more.

Two Enhanced client folders are in use. The newer one (May 2026) has 75 more bodies and another Orc Brute; 368 bodies
with 259,562 frames are evened, and the package is 2,241 MB against 2,249 MB with the client's light. `udd-cli tool
info` tells the packages apart: 994 against 921 bodies with own frames.
