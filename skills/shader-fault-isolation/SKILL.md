---
name: shader-fault-isolation
description: Find what draws a wrong pixel in Dynamapper - which surface, which map cell, which branch of a shader, which value - by running the same build with shaders that paint flat marker colours, and prove the cause with a one-change shader tree. Use for seams, lines, specks, wrong colours, missing or doubled surfaces, wrong draw order or shadows, before editing any shader on a guess.
---

# Find what draws a wrong pixel

Do not guess from the source and do not fix first. Ask the picture one question at a time: **which surface, which cell, which
branch, which value**. Each question is a build you already have, run with a copy of the shaders that paints the answer in
flat colours. A marked run takes about a minute, and no Rust build.

Run the commands from the root of your checkout. The checkout's own shaders are never edited while you search.

```sh
SM=skills/shader-fault-isolation/scripts/shader_marks.py
SC=skills/renderer-scripted-capture/scripts/scripted_capture.py
OUT="${UODYNAMAPPER_SCRATCH:-$HOME/rust-target/uodynamapper-scratch}/YOUR-FOLDER"       # shell variables end with the call: set them each time
```

## 1. Pin the fault down

1. Write a plan that shows it in a still, as [renderer-scripted-capture](../renderer-scripted-capture/SKILL.md) says: one
   place, `zoom = 1.0` if it shows there, the day if it shows by day. **Use this one plan for every run below.**

   ```toml
   start = [1495, 1628, 10, 1]
   style = "kr"
   time = "afternoon"
   steps = [ { capture = "fault" } ]
   ```

   ```sh
   python3 -I -B $SC $OUT/plan.toml plain --binary DYNAMAPPER --out $OUT
   ```

   The examples suit a build made from this checkout. **If yours was made from another one, add `--tree CHECKOUT` to this
   run and to every `shader_marks.py tree` below**, or the marks go into the wrong shaders.

2. Open `OUT/plain/fault.png` and write down the **pixel** of the fault, x and y from the top left of the picture itself
   (not of a scaled preview), and of a good pixel beside it. If a good build exists, let the harness find the pixels:
   [`visual_harness.py where A B`](../renderer-reference-validation/SKILL.md#regression-harness).
3. Sort it before you touch a shader:

   | Check | If yes |
   |---|---|
   | Does the same plan with a build from before the bug look right? | read `git log -p` of the files between the two first |
   | Is a fresh launch at the place right, and only a long session wrong? | not a shader: [renderer-state-stress](../renderer-state-stress/SKILL.md) |
   | Does it show in one style only? | look at what that style alone does (step 5) |
   | Does it show in all four styles? | geometry, depth, cell data or the art: steps 2 to 4 |
   | Does the original client show it too? | it may be right: [renderer-reference-validation](../renderer-reference-validation/SKILL.md) |

## 2. Which surface is it?

```sh
python3 -I -B $SM tree $OUT/trees/surfaces --marks surfaces
python3 -I -B $SC $OUT/plan.toml surfaces --binary DYNAMAPPER --tree $OUT/trees/surfaces --out $OUT
python3 -I -B $SM at 529,206 1166,466 $OUT/plain/fault.png $OUT/surfaces/fault.png
```

```text
.../plain/fault.png
  529,206: 109, 77, 38
  1166,466: 176,174,174
.../surfaces/fault.png
  529,206: 255,  0,255 magenta
  1166,466: 255,  0,255 magenta
```

| Colour | Drawn by | Shader, below `dynamapper/assets/shaders/world/` |
|---|---|---|
| green | the land | `land/main.wesl` |
| cyan | a ground static: a floor, dry ground art | `art/ground.wesl` |
| magenta | an upright static | `art/main.wesl` |
| yellow | a mobile | `art/main.wesl` with `MOBILE_FRAMES` |
| blue, or a mix with blue | the blended pass over it: glass, water statics, a fading roof | the same two art files |
| a darker green, magenta ... | that surface **with a shadow over it** | `art/client_shadow.wesl`, `art/projected_shadow.wesl` |
| the window's dark grey | nothing was drawn there | a hole: a discard, a missing tile, or the shader did not compile |

`colours PNG [--box X,Y,W,H]` prints the share and place of each colour (not for the pictures of step 3, whose colours are
codes); `--radius 2` on `at` prints the pixels around it.
Take marked pictures **by day**: the night and the fog are later passes and darken the marks.

## 3. Which cell is it?

```sh
python3 -I -B $SM tree $OUT/trees/cells --marks cells
python3 -I -B $SC $OUT/plan.toml cells --binary DYNAMAPPER --tree $OUT/trees/cells --out $OUT
python3 -I -B $SM cells $OUT/cells/fault.png --start 1495,1628 --at 529,206 1166,466 300,90
```

```text
529,206: upright static of cell 1489,1627
1166,466: upright static of cell 1508,1617
300,90: land of cell 1481,1629
```

`--start` is x,y of the plan's `start`. Add `--zoom Z` if the plan's zoom is not 1. It does not work with a free camera
(`pose`). Then ask the map what stands there, with [world-data-probe](../world-data-probe/SKILL.md):

```sh
cargo run -q -p uocf-cli -- facet list-area --client-dir '/mnt/dati/_proj_local/_uo_clients/_Ultima Online Classic' \
  --facet 1 --near 1489,1627 --radius 0 --land
#   1489,1627 z   19 0x1296 h 15 post                 Background|Impassable|ArticleA|ArtUsed  land z 20  distance 0
```

Two answers end the search here: the **wrong cell in front** is a draw order fault (`art/depth.wesl` and
`dynamapper/src/render/statics/static_placement.rs`), and the **right cell with the wrong art** is a data fault (tiledata,
atlas, package), not a shader's.

## 4. Does something change the pixel from outside?

A wrong pixel may belong to a healthy surface that something else darkens, lights or clips. Take the suspect away and
compare: here the statics, in the plan `{ set = { enable_statics = false } }` before the capture, as the label `nostatics`.

```sh
python3 -I -B $SM influence $OUT/plain/fault.png $OUT/nostatics/fault.png $OUT/surfaces/fault.png --colour magenta --out $OUT/influence.png
```

```text
drawn (magenta): 555906 pixels; changed without it: 586782; changed where it is not drawn: 33623
  such as 689,0
```

In `influence.png` the red pixels changed although no static is drawn there. In KR-like they are the shadows; in Enhanced
there are none. Red where you expect nothing is the lead.

## 5. Which branch, which value?

Now read the shader from its **end** backwards: `shade_fragment` in `land/main.wesl` and the art files. Pick the
last decision that could give the wrong colour, and mark it. Copy
[marks/land-branch.toml](marks/land-branch.toml), which marks where the land's material stack came from:

```toml
[[edit]]
file = "shaders/world/land/main.wesl"               # below dynamapper/assets
old = "    composed = cache.count > 0u;"            # exact text, spaces included, that occurs ONCE in the file
new = """
    composed = cache.count > 0u;
    mark_branch = select(2u, 1u, composed);"""
```

```sh
python3 -I -B $SM tree $OUT/trees/mine --marks $OUT/mine.toml
```

Rules for a mark that tells the truth:

- **Paint at the very end**, after `out.color` is set, never in the middle: grading, tonemapping and shadows would repaint
  it. Carry the answer there in a `var<private> mark_branch: u32 = 0u;`.
- **Give every outcome its colour**, the "not reached" one too (0). Pure colours only: channels of 0.0 or 1.0.
- **Change nothing else.** Don't return early and don't discard: that changes depth and what lies behind. Keep the alpha.
- **A value** becomes a colour in a known range: `out.color = vec4<f32>(vec3<f32>(clamp(v / 10.0, 0.0, 1.0)), out.color.a);`. A
  picture is in sRGB, so for exact levels write `decode_srgb(...)` as `marks/cells.toml` does, and read them with `at`.
- **A sign or a limit** is easier than a value: `if (v < 0.0)` red, `else if (v > 1.0)` blue, else green. `if (v != v)` finds NaN.
- **Is a cached value stale?** Compute it again from the source in the same fragment and paint magenta where the two differ.

Halve the search with each mark: if the wrong pixels are already wrong at the middle of the function, the cause is above.

### Check that it compiles, before launching

```sh
python3 -I -B skills/shared-machine-runs/scripts/shared_machine.py run --timing "NAME: compile check" -- \
  python3 -I -B skills/renderer-profiling/scripts/shader_registers.py report \
  --against $OUT/trees/mine/dynamapper/assets --shader land,art --style kr
```

A row marked `assets` for each shader means that it compiled. An error names the line:
`1555 |   out.color = land_colour(in);  cannot find declaration of land_colour`. In the app the same fault only leaves the surface
out: the capture then ends with `PROBLEM: ... failed to process shader`, and its pictures are worthless.

## 6. Prove the cause

You have a cause only when **one change** makes the fault go away and nothing else move:

1. Write the smallest edit that undoes the suspect: one branch forced, one constant, one term left out. Make a tree of it
   like a marks file, or switch a setting off:
   `tree $OUT/trees/nogrunge --set settings/shaders/land.toml:painterly.afternoon.effects.enable_grunge=0`.
2. Run the plan with it. The wrong pixels must be right and the good ones unchanged: compare with `at`. If the fault covers a
   whole surface, most of the picture changes. Then judge it against a picture from a build without the fault, or against the
   original client's ([renderer-reference-validation](../renderer-reference-validation/SKILL.md)); without one, say
   that you could not.
3. If the fault stays, the suspect is cleared: say so in your notes, and go back to step 5 with the next one. Don't stack
   a second change on the first.

Only now edit the real shader. Then check the fix in **all four styles**, by day and at night, at zoom 1 and far out, and
with the [regression harness](../renderer-reference-validation/SKILL.md#regression-harness): a fix in shared code moves
other views.

## Mistakes to avoid

- **Fixing what looks odd in the source.** If no mark pointed at it, it is not the cause.
- **Reading a pixel off a scaled picture.** Coordinates are those of the PNG, 1280 x 800 unless the plan says otherwise.
- **Timing a marked build.** Marks let the compiler drop work. For costs use [renderer-profiling](../renderer-profiling/SKILL.md).
- **Leaving marks behind.** Nothing of this belongs in a commit: `git diff dynamapper/assets` must show the fix alone.

| Message | Do |
|---|---|
| `its \`old\` text occurs 0 times` | the shader was changed since: open the file, find the line that does this now, correct `old` |
| `occurs 2 times` | add the line before or after it to `old` and `new` |
| `no cell (...)` from `cells` | an edge or the blended pass: take the pixel beside it |
| `... exists: remove it` | delete that tree (`rm -r $OUT/trees/NAME`) or pick another name |

`check` tells whether the marks of this skill still fit the shaders; its test fails when they don't:
`python3 -I -B skills/shader-fault-isolation/scripts/test_shader_marks.py`. When a shader's end changes, correct the marks in the
same commit. Delete `OUT` when you finish.
