# Enhanced Client and Kingdom Reborn: animated items

- `UOSA.exe` 4.0.102.3, SHA-256 `5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50`
- `UOKR.exe` 2.58.0.6, SHA-256 `1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43`

Versions from the PE version resource. **confirmed** = read in the code; **probable** = inferred.

## The clock (UOSA.exe 4.0.102.3)

- `UOObjectComponentAnimationTile::Initialize` 0x0042c710 loads the AnimationDefinition of the item id, sets the
  component's time (+0x40) to the definition's start value (+0x14, 0.0 in all 1,102 entries) and appends the
  component to a global list (`UOAnimatedComponents::Add` 0x00412000). Without a definition it returns false.
  **confirmed**.
- `UOAnimatedComponents::UpdateAll` 0x00411f80 calls `Update` (vtable +0x18, 0x0042e5a0) of every component in the
  list with the frame time in seconds, capped at 0.1 (0x00ca4a10). It is called from the world's frame update
  0x00470180. **confirmed**.
- So the clock is **per object, from the creation of its component**. It stands still while the component is not
  shown (+4 is 0) and while `UOObject::IsBelowCeiling` 0x0044ee40 is false. Two items of one graphic made at
  different times are apart by that difference. **confirmed** for the clock; the last sentence is its consequence,
  not watched.

`Update(dt)`, 0x0042e5a0:

```
time += dt
total = sum of the set's frame times; if total == 0.0: total = 1.0      # 0x0042e6bd..0x0042e6d8
while time > total:                                                    # 0x0042e6e4
    if play_once: break                                                # flags1 bit 39: the last frame is held
    time -= total; set = the set's next one, or the definition's second set
frame = FrameAtTime(time)                                              # 0x00833654, at most count - 1
```

**Seconds 0.0.** `FrameAtTime` subtracts each frame's time and returns the first frame at which the rest is below
zero. With 0.0 it never is, so it returns **the last frame, always**. **confirmed** in the code. Seven entries have
0.0 (0x140C, 0x2354, 0x235C, 0x2364, 0x2AE9, 0x2B0E, 0x36BC). Only 0x2AE9 is drawn animated, and its last frame is
0x2AE9 itself: the base picture, as in the Classic Client.

**Frame size.** `Show` 0x0042cf10 makes one quad as wide and as high as the largest frame (`BuildSharedQuad`
0x0042cbc0), moved by half the difference to the base frame, and a table of texture coordinates
(`BuildFrameTexcoords` 0x0042d400). A new frame only copies its coordinates (0x0042e753). **confirmed**. Where a
smaller frame sits inside its cell was not read.

**Units.** Of 1,090 items with a definition and a non-zero Classic interval, 753 have exactly the Classic interval /
16 seconds, 8 have interval / 10, and 329 another value (0.2 s for 3, 0.15 s for 2). The Classic Client plays the
same items at interval x 100 ms, so most run 1.6 times slower there.

## Which component draws (UOSA.exe 4.0.102.3)

`UOObject::CreateComponents` 0x005befd0, choice at 0x005bf082..0x005bf0ce, all **confirmed**:

```
animated = flags1 bit 24
        or (flags2 bit 24 and not flags2 bit 19 (UseNewArt))
if animated and not forced static:
    tile animation; if its Initialize fails (no AnimationDefinition): static sprite     # 0x005bf268
else:
    foliage component (flags1 bit 17) or static sprite
```

- Mobiles and corpses take their own animation components before the tile animation (object vtable +0x100, +0xdc).
- flags1 bit 33 without bit 23: no component at all. Both bits: light and effects, no picture. flags1 bit 25:
  nothing, unless 0x005b8060 returns 3 (a mode that was not identified).
- A light component is added when the definition has a light shader.
- **Effects are added besides the picture, never instead of it.** The effects component (slot 4) is made when the
  AnimationDefinition has frame effects or the tileart record has effects. Nothing in `CreateComponents`,
  `UOObjectComponentEffects::AddEffect` 0x00443e90 or `UOObjectComponentSprite::Initialize` 0x00444b10 hides the
  sprite. An item that shows only its effect does so because its texture is blank.

| Item | flags1 | flags2 | World texture | Definition | Effect | Drawn as |
|---|---|---|---|---|---|---|
| 0x3517 waterfall | 0x1 | 0x1080001: bit 24, UseNewArt | `00005703_blank.tga` | 0.375 s, 0x3517..0x351C | by hue: `00013591_waterfall.nif` for 0 | static blank sprite + effect; **the definition is not used** |
| 0x3518 waterfall | 0x800000001 | 0x800080001: UseNewArt | `00013592_Waterfall.tga` | none | the same | static sprite + effect |
| 0x0A07 wall torch | 0x800000 | 0x1804004: bit 24 | `00002567_wall_torch.tga` | 0.25 s, 0x0A08 0x0A09 0x0A08 0x0A09 0x0A07 | `torchflame.ems`, scale 0.5 | **tile animation + light + effect** |
| 0x0DE3 campfire | 0x1800000 | 0x1800020: bit 24 | `00003553_Kindling.tga` | yes | `00003555_Fire.nif` | tile animation + light + effect |
| 0x19AB fire | 0x800000 | 0x1800020: bit 24 | `00005703_blank.tga` | yes | `00006571_Fire.nif` | tile animation + light + effect |

The waterfall's effect is a PropertyFlag effect (type 12) with the hue as key: 0x34 `00017390_SwampFall.nif` (also
0x98), 0x21 `00016390_bloodfall.nif`, 0x163 `00018390_AcidFall.nif`.

Of the 1,099 items below 0x10000 with a definition, 884 are drawn animated (781 by flags1 bit 24, 103 by flags2
alone) and 215 static: 84 because of UseNewArt, 131 because neither bit 24 is set.

## Kingdom Reborn (UOKR.exe 2.58.0.6)

`UOObject::CreateComponents` 0x00569cb0, choice at 0x00569ce5..0x00569d0a, **confirmed**:

```
animated = flags1 bit 24
        or (flags2 bit 24 and the setting displayLegacyWorldArt)
```

- The setting is the byte 0x00c93b31, read and written under the name `displayLegacyWorldArt` (0x0047e983,
  0x0047e34a). Its default is 0 (0x0047bb06, 0x0047b9e7). There is no UseNewArt test here.
- The rest is as in the Enhanced Client: the sprite replaces a tile animation without a definition; effects are
  added besides the picture; flags1 bit 26 (0x4000000) leaves the picture out.
- KR's tileart gives 0x3517 flags1 0x1, flags2 0x1000001 (bit 24), the blank texture, a definition and an effect by
  hue; 0x0A07 flags1 0x800000, flags2 0x1804004 (bit 24), the torch texture, a definition, a light and
  `torchflame.ems`. So **by default 0x3517 is a static blank sprite with its effect, and 0x0A07 a static torch with
  its flame effect and light**. With legacy world art on, both are tile animations. **probable**: from the data and
  the code, not watched.
- The tile animation's `Update` 0x00422ce0 has the same rule: time per object from the definition, frame time capped
  at 0.1 s (`UpdateAll` 0x0040e6c0, 0x00b4e8fc), total 0.0 taken as 1.0 (0x00b4e8bc), and the same search for the
  frame (0x0049c150), so 0.0 seconds again hold the last frame. It wraps at `time >= total`, not `>`. It switches
  between one scene node per frame instead of moving texture coordinates. **confirmed**.
