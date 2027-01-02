# Pictures and effects of the items that the Enhanced Client shows by effects

What is drawn for an item whose Enhanced art is blank because its client shows it by a particle effect: most
waterfalls, lava falls, fires, fields of fire and swamp bubbles. This note holds the counts, the measured places and the
reasons; the rules themselves are in [Render style rules](../dev_wiki/rendering/STYLE_RULES.md), section 1. How effects
get into the frame is in [Particle effects](../dev_wiki/rendering/PARTICLE_EFFECTS.md).

Places are given as map and cell, so that each can be looked at again.

## Which items

Three conditions, all of the Enhanced data:

- the art is blank (`00005703_blank.tga`): the item's own picture, or most of its animation's frames
  (`shown_by_effect_alone`);
- the tileart record holds an effect. 651 of the 783 items with a blank picture have none and stay empty as in the
  client, though Classic art has pictures for them: the parts of trees, sails and lighthouses that the art of the part
  beside them holds (they would show twice), markers, light sources, and the later frames of a fire or a waterfall;
- it is not a HoverOver item, whose effect the client leaves out too (the sparkle 0x5683).

They are 143 items (2026-12-23), 78 of them on the six maps with 9,767 statics. Most, such as the lava fall 0x1A47, have
the Animation flag in tileart's `flags2` alone, by which the client plays Classic-style art, not the art we draw. The
torch 0x0A07 has it there alone too, and plays, as its Enhanced art has a picture in each frame. In Enhanced art an item
whose own picture is blank stays still and blank even if its frames have pictures, and so does one most of whose frames
are blank, such as the magic field 0x398C: these are the ones drawn from Classic art or from stand-ins instead.

Under KR land the lava 0x343B takes its KR texture; no other item with an effect is drawn from KR art that is blank. An
item with an effect beside a picture (torches, braziers, fireplaces) keeps its Enhanced picture.

For 12 of the 143, mostly magic fields, the Enhanced art has a still picture and mostly blank frames. With
`animate_static_items` off those 12 show their Classic first picture, not the Enhanced one: a field of fire its flames,
the paralysis fields 0x3967 and 0x3979 a row of dots, from which their Classic frames grow.

With `effect_frames` on `classic` the painted pictures below are left aside, and an upright item that the Enhanced art
animates beside its effect (wall torches, braziers, fountains, forges) is drawn from Classic art too, so that no painted
flame burns beside Classic fires. A still picture beside an effect, and a surface, keep their Enhanced art.

## Painted stand-ins

For 38 of the 143 the Enhanced and KR art has a painted picture of each frame, which the item's record does not name (it
names the blank one). `tex_art_ec.uddp` holds them as stand-ins
([UDDP_FORMATS](../dev_wiki/UDDP_FORMATS.md#73-tex_art_ecuddp) §7.3).

- An item drawn from them is an Enhanced sprite like any other: scale, tile data and dye, its frames and their seconds
  from `AnimationDefinition.uop`, which the client itself does not play for it.
- An item with a frame that has no picture has none at all: no item shows both arts.
- A frame of these items that the map places by itself, as those of the waterfalls on map 5, shows its picture too.
- So do, to match the parts beside them, some parts whose records name pictures of their own: the lower walls 0x1A2D and
  0x1A32 and the burst 0x1A43 of the lava fall that faces south-east, and the further pictures of the small crest 0x34ED
  (to 0x34F2) and of the stirred water 0x3505 (to 0x350A), which the client does not play.
- With a package that has no stand-ins the items shown by an effect alone keep their Classic art, and those parts and
  frames the picture that their record names.

### Their repair

The client covers these pictures with its effects: each tile has its own light and shade and a hard, ragged side, and
its colour is not that of the land's liquid. So the packer repairs them, for the liquids of the Enhanced land
(`stand_in_repair.rs`). User, 2026-12-23: smooth and blended into the land beside them, rather than Classic.

| Items | The repair |
|---|---|
| the waterfalls 0x34ED–0x3528 and the lava falls 0x1A19–0x1A42, 0x1A47–0x1A70 | painted anew from the light and shade of the client's pictures: the threads of the water or the crust of the lava run on from tile to tile and from step to step; the lava's runs down from frame to frame; the crest fades out of the liquid above, the foot into the one below; the colours go from the land's liquid to foam or glow |
| the bursts 0x1A43, 0x1A71 and 0x352D | their own light in those colours, faded round the rim |
| the swamp ripples 0x3213 | the rings alone, as light and shade over the swamp |
| the lava bubbles 0x1A75, 0x1A7C and 0x3459, the swamp bubbles 0x322C | none |

### How they are drawn

- They blend by their own alpha, whatever the terrain transitions are set to, are graded as the land is, and are shaded
  evenly, as flat art: a foot and a top of their own would show at every step of a fall.
- Over KR land a light for the waterfalls and one for the lava falls (`STAND_IN_LIGHT_OVER_KR_LAND`) bring them to its
  darker water and lava.
- At night they are no static to the lights (the light scene leaves them out), so a light falls on all of a fall and is
  not cut along the wall behind it.
- The walls of a fall are painted for steps of 10 z. Where the next piece of the fall begins 11 to 13 z over a wall, the
  wall is drawn once more right under that piece, or a line of rock crosses the fall: the next piece in its cell (map 5
  at 929,469), or that in the cell diagonally behind, which the screen shows 11 z higher (map 0 at 6271,1783).
- A foot or stirred water of the map 2 to 8 z under all four corners of its cell's liquid land is left out: only the
  teeth of its spray stood out of the liquid (map 5 at 945,480 and, of lava, 984,310). Where that land slopes down to
  it, it shows (map 1 at 5190,789), unless the land rises from it by 11 z or more to the cell's nearest corner: that
  slope faces away, and the foot lies behind it (map 5 at 903–909,535).

## Still liquid under them

The foot of a waterfall or a lava fall, the stirred water before a waterfall and the ripples are seen through. Where the
style draws no liquid on their cell, as on the tiers of a fall and in the dungeon pools, the land's still water
(0x3494), lava (0x12EE) or swamp (0x326A) is drawn under them as a tile of its own, and picked as the item
(`still_liquid_under`).

- **It lies under a foot and the stirred water unless the way ahead of them is open and dry**: there, on a ledge or on
  dry land, it would show as a dark diamond (map 3 at 330,1880).
  - The way is not dry where liquid or the next step of the fall is ahead, or that step begins in the cell itself. A
    piece of a lava shore (0x12EE–0x134D) is liquid too (maps 0 and 1 at 6667,129).
  - Before water it is not open where something rises ahead over the piece's z, as the wall of a basin does (map 2 at
    1762,41). Before a lava foot that is a boulder, and still lava showed there at night as a dark patch in the bright
    foot (map 2 at 972,489 and 972,493).
  - Stirred water with its fall behind it is itself the water ahead of that fall.
- **On liquid land.** Land within two cells of other land has some of its rock or sand blended into it, so still water
  covers it too (map 5 at 1175,1069). Under the foot of a lava fall that rock glows, and still lava would end in a hard
  corner beside it, so lava land gets none (map 2 at 862,509). Still liquid takes the dye of the item, which the land's
  has not, so a dyed foot on liquid land has none (map 1 at 6332,468).
- **Which tile.** The still water is 0x3494 and not 0x1798, which looks the same, for its height: with it, it lies over
  a floor at its z in the draw order, such as the pavers of a basin (map 0 at 5447,3121). The still lava is the plain
  0x12EE: the one with a height, 0x3296, has a crust of rock and would lie over the foot.

## Whole tiles of liquid

A whole tile of liquid is Wet, with Classic art of 44 × 44 px: the swamp 0x3220, the ripples 0x34D1, the lava 0x343B and
five more. Where the style draws liquid on its cell within 1 z of it (Enhanced or KR liquid land, or a static drawn from
that land's liquid, such as the water 0x179A), the client shows the effect over the seamless liquid, which the tile
would cover with a diamond of another colour. So a static of the map drawn from Classic art is left out there, and not
hovered. A placed item is always drawn, or it could not be picked.

- Elsewhere the tile is drawn, as it is mostly the pool itself: the dungeon pools of 0x3220 and 0x3226.
- The swamp 0x3213 is such a tile too with a package that has no stand-ins; its painted rings are always drawn.
- Of the 965 on the six maps, 667 of them 0x3213, 835 lie on liquid land, 9 on a liquid static and 121 on neither.
- Always drawn: the bubbles 0x322C and 0x3459, smaller than a tile, and the tiles that are not Wet: the whirlpools
  0x34B5 and 0x3490, nowhere on liquid at their height, and the lava 0x1A71, one of the tiles that make up a lava burst
  (map 4 at 1176,678), whose own lava shows around it.
- Two places known to show a diamond on drawn liquid are left so: the swamp 0x3213 at map 4 266,1129, whose land is a
  swamp's shore, not liquid (with stand-ins, the still swamp under its rings), and the whirlpool 0x34B5 at map 3
  358,1959, 5 z over its cell's water.

### Swamp tiles with a picture of their own

0x3241 and 0x3236, and the further frames of these and of the swamp items above, have an Enhanced or KR picture. On the
swamp's land it was a diamond of an even green, so they are left out on that liquid too, whatever `effect_display` is
set to (2026-12-24). Of the 662 on the six maps 622 are left out.

- One stays where an opaque piece of a swamp pool (0x3258–0x326F) lies on one of its four sides within 1 z of it, as far
  as the pieces of a pool close up: the pool would have a hole without it (maps 0 and 1 at 5190,697, map 5 at 1023,1017
  and 1105,3138).
- So do the items the water shader draws, such as the stain of blood 0x1CD9 on the lava of map 2 at 1724,1223, and the
  four tiles that hang 20 z over the swamp (maps 0 and 1 at 5684,2941 and 5721,3016).
- How the client draws them on the swamp's land is unread ([TODO](../TODO.md)).

## Shadows

These sprites cast none, neither KR-like's nor UOD-Painterly's projected one, as the effect they stand in for casts
none. The KR client's own shadow is a copy of its picture of the item: blank for all but the 12 above, whose still
picture's shadow is left out with that picture. Nor do they darken what lies under them, as a floor or a roof over it
does in UOD-Painterly (`chunk_covers`), though the lava bubble 0x3459 has the Surface flag in the Enhanced tile data
(map 2 at 979,493).

## Where the effects play

With `effect_display` on `particles` or `both` an item plays those effects of its tileart record that loop: 250 items
on 2026-12-30.

- **Dye.** The hue of an item picks the case of an effect that has any: a waterfall is blood with 32 and 33, swamp with
  52 and 152, acid with 355; the bubbles 0x090D are red with 237. An effect without cases, such as a fire, plays in its
  own colours whatever the hue, as in the client.
- **No effect, so the frames stay:** an effect with no case for the item's hue (map 1 at 6333,470), or an item none of
  whose effects ever shows anything (the flames of the wall torches, which draw nothing in the client either: their
  frames are in the item's picture).
- **Place.** An effect stands at its item's base, is ordered as an upright picture there, and is hidden by what stands
  in front of it. What reaches below the ground there lies on the ground, as the feet of a mobile do, and fades out over
  three rows of cells (`effect_ground_cover`): the drops of a fall are longer than its cliff. The piece of a fall lies
  over the cliff of its own cell and those beside it, and a foot of a fall that is placed in liquid behind the slope of
  its cell shows none (`effect_place`).
- **Missing files.** Two pieces of the lava falls whose effect files no client has play those of their neighbours
  (`LAVA_WITHOUT_EFFECT`).

### Still liquid under the effects

Without it the rock, the sand and the black floor of a dungeon show through them. It lies under the effects that are
seen through as their pictures are, under those whose pictures are a whole tile of liquid (0x34D1, 0x3490, 0x34B5, the
swamps and lavas of `EFFECTS_OVER_LIQUID`), and under the tops of the falls. Where the frames show too, with `both`,
the liquid is that of the pictures above. Under effects alone the rules are the same, but for four:

- **Below a foot** the next step of the fall counts only where the liquid runs on at the foot's height, over the top of
  that step. The painted walls hide the rock and the effects do not, so that still water on a ledge above the next step
  would end on the cliff in a hard corner (map 5 at 939,483).
- **Over a pool up to 3 z below it** a foot has no still liquid of its own. On that pool lie the last drops of the fall
  and the rocks, which still liquid at the foot's height would hide, and it would end over the shore in a hard corner
  (map 5 at 506,1776). On maps 0 and 2 to 5 the feet of 34 falls stand 2 or 3 z above their land.
- **Under the top of a fall** lies the water of the pool right before it, at most 3 z higher, at the pool's height but
  not above the top's own (`liquid_before_top_z`): in a canal and between two tiers the floor showed in a strip there
  (map 3 at 383,1943, map 2 at 577,454). A top that a longer fall begins with has none: rock belongs behind it.
- **Over the top of a low fall**, 5 z high, the pool behind it runs on, at its own height and under the effect
  (`liquid_over_top`): the drops begin 20 pixels past the edge of that pool, and the ground showed in a strip there (map
  2 at 577,454, map 1 at 1320,531). None where the pool has a wall to its edge, over which the drops fall (the basin of
  a statue, map 1 at 3701,2216), or lies more than 7 z over the top, on a cliff (map 5 at 317,1701). The drops of the
  higher tops begin at the edge, and water there would lie over the rock beside them.

### Walls of a fall

A wall is added to complete a fall only over a gap of 2 z or more where the effects play (`PLAYED_WALL_GAP_Z`), over 1 z
where the pictures show (`walls_up_to_next_piece`). The drops of two walls over each other are brighter, in a band
across the whole fall, which is worse than the faint line that 1 z leaves (map 0 at 6271,1783). 2 z leave the rock bare
in a dark bar (map 5 at 929,469).

### Effects over their own pictures

With `both`, the effect of a crest or a wall plays over the pictures of its own fall around it: those above it, up to
15 z, and that of the piece beside it one row nearer, up to 2 z higher. In the plain order the picture of each piece
hides the water of the one below it, in dark bands across the fall and yellow lines across the lava, and each crest the
edge of its neighbour's drops.

- The pictures of the nearer row stay over it where another static stands on the crest or right before it, or the drops
  would lie over that rock (map 5 at 501,1775).
- The foot has no such order: its foam would lie on the rocks before it.
