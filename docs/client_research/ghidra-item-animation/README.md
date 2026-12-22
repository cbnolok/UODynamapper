# ghidra-item-animation

How the official clients pick the frame of an animated item (tiledata's Animation flag) over time: the Classic
Client from `animdata.mul`, the Enhanced Client and Kingdom Reborn from `AnimationDefinition.uop`.

**Answer.**

| | Classic 7.0.102.3 | Enhanced 4.0.102.3 | Kingdom Reborn 2.58.0.6 |
|---|---|---|---|
| Animated when | tiledata flags bit 24 | flags1 bit 24, or flags2 bit 24 without UseNewArt (flags2 bit 19) | flags1 bit 24, or flags2 bit 24 with the setting `displayLegacyWorldArt` (off by default) |
| A frame lasts | interval x 100 ms | the definition's seconds, mostly interval / 16 | the definition's seconds |
| Clock | one tick counter for all | per object, from its creation | per object, from its creation |
| Interval 0 | the base picture stays | the last frame stays | the last frame stays |
| Frame size | each frame by its own | one quad of the largest frame | one node per frame |

- In `animdata.mul` the "unknown" byte is the start index and the "start" byte a phase in ticks.
- Classic map statics, dynamic items and multis follow one rule. Their changes fall on the same ticks; the frame
  index is each object's own.
- An animated frame is not followed. Placement and picking use the current frame.
- In the Enhanced Client an effect never hides the sprite. The waterfall 0x3517 is a static blank sprite with a
  `.nif` effect, and its definition is not used; the wall torch 0x0A07 is a tile animation with a light and a flame
  effect.

Findings: [results/classic_item_animation.md](results/classic_item_animation.md) and
[results/uosa_uokr_item_animation.md](results/uosa_uokr_item_animation.md). Each is marked **confirmed** (read in
the code) or **probable** (inferred). No client was run, so nothing here was compared with a picture of one.

## Programs

| Ghidra program | Source | PE FileVersion | SHA-256 |
|---|---|---|---|
| `/classic/classic_7.0.103.0_client.exe` | `_Ultima Online Classic/client.exe` | 7, 0, 102, 3 | `4d857f2f5f8bf350bc50a87ee66b2236bfa480e712e9546c740ff04f9106690a` |
| `/UOSA.exe` | `_Ultima Online Enhanced/UOSA.exe` | 4, 0, 102, 3 | `5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50` |
| `/UOKR.exe` | `UO - Old KR/UOKR.exe` | 2, 58, 0, 6 | `1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43` |

The first program's name says 7.0.103.0; its version resource says 7.0.102.3. The client folders are under
`/mnt/dati/_proj_local/_uo_clients/`. Do not commit the binaries or anything extracted from them.

The tracing was done on a copy of the Ghidra project `UOSA`. **The project itself does not hold these names yet**:
run the script there with `--apply`.

## NameItemAnimationCode.java

GhidraScript, category `ECResearch`, built like `ghidra-classic-defs/NameClassicDefCode.java`.

```
NameItemAnimationCode.java OUTPUT_FILE [--apply]
analyzeHeadless PROJECT_DIR PROJECT -process PROGRAM -noanalysis -scriptPath <this folder> \
    -postScript NameItemAnimationCode.java <scratch>/names.md --apply
```

- It names fixed addresses of the programs above, selected by SHA-256; any other program is refused.
- Every address is checked first (`calls:`, `calledby:`, `ref:`, `string:`, `const:`). A failed check is reported
  and nothing is named.
- `OUTPUT_FILE` is created with CREATE_NEW. Without `--apply` the script only reports. With `--apply` it renames
  DEFAULT functions into `UOClassicItemAnim` (Classic), `UOObjectComponentAnimationTile`, `UOAnimatedComponents` and
  `UOObject`, adds the tag `UO_ITEM_ANIMATION` and sets the plate comment
  `NameItemAnimationCode: UO_ITEM_ANIMATION <name> [(probable)]: <evidence>`. Names of another source are kept.
- Functions the findings quote by a name that is not in the script's list are named by the sibling studies:
  `GameLoop_Tick` and `TickMobiles` (`ghidra-classic-frames`), the tile animation's `Initialize` and `Update`,
  `FrameAtTime` and `LoadAnimationDefinition` (`ghidra-animation`), `CreateComponents` of UOSA.exe and
  `UOObjectComponentEffects::AddEffect` (`ghidra-effects`, `ghidra-tileart`).

Results of the 2026-12-22 runs, headless Ghidra 12.1.4, on a fresh import of each executable with default analysis:

| Program | First `--apply` | Second `--apply` |
|---|---|---|
| client.exe 7.0.102.3 | tag created, 20 functions renamed and tagged, 20 plate comments | `changes: none` |
| UOSA.exe 4.0.102.3 | tag created, 13 functions renamed and tagged, 13 plate comments | `changes: none` |
| UOKR.exe 2.58.0.6 | tag created, 10 functions renamed and tagged, 10 plate comments | `changes: none` |

No mismatch, kept name or conflict. The counts were the same on the copy of the annotated project. The probes (a
read-only decompile and cross-reference script, and Python readers for the censuses) were throwaway and are not
kept.
