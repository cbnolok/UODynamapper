# Classic Client: how an animated item picks its frame

`client.exe` 7.0.102.3 (PE version resource; Ghidra program `classic_7.0.103.0_client.exe`), SHA-256
`4d857f2f5f8bf350bc50a87ee66b2236bfa480e712e9546c740ff04f9106690a`. **confirmed** = read in the code; **probable** =
inferred.

## The record

`AnimData_Load` 0x005429a0, called once at startup (0x005ff367), reads `animdata.mul` into 65,500 records of 0x48
bytes at `[0x00a57f20]`. Before every eighth record it drops a 4-byte group header. **confirmed**.

| Offset | Bytes | Meaning |
|---|---|---|
| +0x00 | 64 | signed offsets, added to the item's graphic |
| +0x40 | 1 | start index ("unknown" in the usual descriptions) |
| +0x41 | 1 | count |
| +0x42 | 1 | interval in ticks; 8 where the file has no record (0x005429c2) |
| +0x43 | 1 | phase in ticks ("start" in the usual descriptions) |

## The rule

`ItemAnimation_Tick` 0x00542ac0 runs once per `TickMobiles` 0x005bc160 (tail jumps at 0x005bc763 and 0x005bc778). It
adds 1 to one global counter (`[0x00a57f24]`) and walks the list of animated objects (head `[0x00afb700]`, next
+0x54). **confirmed**.

```
tick += 1
for each object in the list:
    if object.is_hidden(): continue                      # vtable +0x3c, 0x00542b21
    rec = animdata[object.base_graphic]                  # +0x38, 0x00542b37
    if object.index == -1: object.index = rec.start      # +0x94, 0x00542b30
    if rec.interval == 0: continue                       # 0x00542b52
    if (rec.phase + tick) % rec.interval != 0: continue  # 0x00542b5d..0x00542b6f
    if object.last_tick != tick:                         # +0x90
        if play_once and index >= count - 1: hold
        else: index += 1; if index >= count: index = play_once ? count - 1 : 0
        last_tick = tick
    object.shown_offset = rec.offsets[index]             # +0x3c, 0x00542bff
```

- **play_once** is bit 39 of the base graphic's tiledata flags (0x00542afe; 15 animated graphics of the current
  tiledata.mul, 0x9F42 to 0xA657). The byte +0x95 of an object, set from an argument of the dynamic item constructor
  0x005b0770, cancels it.
- **Interval 0** never changes the frame: a new object keeps offset 0, its base picture.
- **Start index.** Before its first change an object shows offset 0, and the first change shows
  `offsets[start + 1]`. The data fits: `offsets[start]` is 0 for 952 of the 963 graphics with the flag, frames and
  an interval; the other 11 have no zero offset at all.
- **Phase** shifts the ticks at which a graphic changes. 81 animated graphics use it (e.g. 0x10DA, 0x10DB, 0x10DC:
  interval 15, phases 1, 2, 3).
- **Animated frames are not followed**: the record is always the base graphic's.
- **Count is not tested.** With count 0 or 1 each change would show `offsets[0]`. In the data all 2,082 animated
  graphics with count 0 have interval 0, so they stay still.

## Time

One tick is nominally 100 ms, so a frame lasts **interval x 100 ms**. The constants are **confirmed**, the 100 ms is
arithmetic on them:

- The main loop (0x005ff77c..0x005ff7d3) calls `GameLoop_Tick` 0x005a4a00 when the clock (`[0x01f6ddb4]`, a function
  pointer, probably `timeGetTime`) has moved by the period `[0x00aba640]`, and then adds one period to its mark. The
  period is 0x32 = 50 ms; the only write is at 0x005a7418. Two periods or more behind, it runs one tick (two when
  the option byte 0x00affd39 is set, whose name was not found) and drops the rest.
- `GameLoop_Tick` runs `TickMobiles` when at least 0x4c = 76 ms have passed since the last run
  (0x005a4a94..0x005a4a9d, system time) and then sets the mark to now, without carry. On a 50 ms grid that is every
  second call.

A client that cannot keep the 50 ms grid gives other steps, never under 76 ms. The time does not depend on the frame
rate otherwise, and lost time is not made up. ClassicUO's 100 ms a unit agrees. The Enhanced Client's data divides
the same interval by 16 a second (62.5 ms) instead; see [uosa_uokr_item_animation.md](uosa_uokr_item_animation.md).

## Which objects

- The only test is bit 24 of the base graphic's tiledata flags, in `CObj_Insert` 0x005b4700
  (0x005b4754..0x005b4783). **confirmed**.
- `CObj_Insert` is vtable slot +0x64 of every world object class (CObj, CDynamicObj, CMapObj, CGhostObj,
  CContainerObj, corpses, mobiles, CSpellBookObj, CMultiMagicFloorObj). Map statics come from `LoadMapStatics`
  0x00595240, multi and custom house pieces from `CreateMultiPieces` 0x005a7e70, both as plain CObj. So **map
  statics, dynamic items and multis share one rule**. **confirmed**.
- **In step?** All objects of a graphic change at the same ticks. The index belongs to the object: it starts at the
  start index, stands still while the object is hidden, and is not cleared when a pooled static is reused
  (`CObj_Reset` 0x005afc30 clears +0x3c only, `CObj_Construct` 0x005aff80 sets +0x94 to -1). **confirmed**. So
  statics loaded together are in step, and statics loaded or hidden at different times can be whole frames apart.
  **probable**: it follows from the code, it was not watched.

Hidden (`CObj_IsHidden` 0x0044aec0) includes: outside the display grid, above the ceiling the player stands under, a
frame whose tiledata has bit 16 (0x10000), foliage hidden around the player.

## Placement and picking

- The picture is art id base + shown offset (`CObj_GetFrameArt` 0x005b1a80; the base id after `art.def`, +0x3a).
  **confirmed**.
- The box uses the **width and height of the current frame**, not the base's (`CObj_UpdateBounds` 0x0044e2e0, sizes
  read at 0x0044e325 and 0x0044e329): centred on the cell by half its width, bottom on the cell's bottom, like any
  still static. It is computed again at every change (vtable +0x10, `CObj_AddToDisplay` 0x0044e1a0). **confirmed**.
- Translucency, partial hue, no-draw and the background bit of the sort key come from the tiledata of the
  **frame's** graphic (`CObj_GetFrameTiledataFlags` 0x005b1b20, and `CObj_Draw` 0x0044e3a0). **confirmed**.
- Picking (`UOClassicAnim::ObjectFrameHitTest` 0x0044fd50, items at 0x00450724..0x004507fa) tests the pixel of the
  **current frame** (`ArtPixelAt` 0x005d7b90) in that box. Container gumps (0x004c0da0) do the same. **confirmed**.

## Not the same rule: effects

Graphical effects (`CMissileGump`, vtable 0x006a890c, update 0x004ec370) read the same table, but animate when count
is not 0 without the flag test, keep an index per effect from 0, and take byte +0x43 as a first delay. Their tick
was not settled.

## Data census

`animdata.mul` and `tiledata.mul` of the 7.0.102.3 folder: 3,046 graphics have the Animation flag, 2,082 of them
with count 0; 964 have frames, one of these (0x2AE9) with interval 0. 137 graphics have frames but no flag: they do
not animate. In 762 of the 964, a frame other than the base has the flag itself.
