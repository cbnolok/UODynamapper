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
- **Lines between the limbs from brightness or normals.** They look like cracks in the skin. Depth finds the edges: 81 %
  right with Depth Anything 3 Mono Large, 14 % with brightness.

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
- **The dragon's back**, seen walking away, turns from salmon to sand in frame 4 of 10.
- **Metal and shine go with the light:** the titan's shoulder plates would look like clay, so it keeps the client's.
- **Most creatures get darker**, not only less burnt: ogre, skeleton, lich and orc gain little and are harder to see at
  night. `darken=false` or `light=false` in the table gives one of them its light back.
- **Riders keep the client's light**, as all people do, and stand out more from their evened mounts.
- **Creatures of air, fire or glow** have no surface for light to fall on. Those found are left out in the table; new
  client bodies have to be looked at.

## Cost

Full packs of 2027-01-02 on 20 threads of the laptop, charger on, nothing else running, from the older Enhanced client
(351 evened bodies, 246,662 frames): 1,144 s with the evening and 233 s without, 914 s of it the evening itself. The
package is 2,037 MB against 2,046 MB. The renderer does nothing more.

Two Enhanced client folders are in use. The newer one (May 2026) has 75 more bodies and another Orc Brute; 369 bodies
with 260,352 frames are evened. `udd-cli tool info` tells the packages apart: 994 against 921 bodies with own frames.
