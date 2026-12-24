# Web map export

How `tools/webmap-export-cli` and Dynamapper's offscreen export mode turn a facet into a Leaflet tile pyramid: the
decisions, the contract between the two programs, what makes the frames fit together, and the measurements behind the
WebP choice. Built and in use since 2026-11-01. The Classic export of facet 0 is complete; the open limits are at the
[end](#limits).

The tool is `tools/webmap-export-cli` (`src/geometry.rs` projection, `src/formats.rs` files, `src/pilot.rs` seam test).
The renderer side is `dynamapper/src/export.rs` with `dynamapper/src/export/` (`job.rs`, `placement.rs`,
`readiness.rs`, `capture.rs`, `spool.rs`).

## Decisions (2026-11-01)

The user approved every one of these, and confirmed the format on 2026-11-04 after the colour measurements:

| Question | Decision |
| --- | --- |
| Format | Lossy WebP through libwebp, **method 4, quality 85, sharp YUV**. **No JPEG XL set.** |
| View | Isometric as rendered, at client scale (44 px per tile), all statics, fixed daylight, no lights. |
| Capture | An **offscreen export mode** in the renderer (`DYNAMAPPER_EXPORT_JOB`). The control channel stays for the seam test (`pilot`): its frames are limited to the window and hold whatever the window shows. |
| Facets | **Britannia first.** |
| Tile size | **512 px**: about 145k files for Britannia, against 578k at 256 px. |
| Viewer | **Leaflet 1.9.4 vendored** into the output, so it works offline. |
| Coordinate readout | **z = 0** approximation; it reads about z / 11 tiles off on raised ground. |
| Location | The crate `tools/webmap-export-cli`: it drives another program, and it keeps libwebp out of the other tools. |
| Downsampling | **sRGB 2 x 2 box** average, always from lossless data, never from lossy tiles. |

- The files of an export are TOML, read strictly: unknown or missing keys are errors.
- `plan` writes `state/plan.toml` once and refuses an existing plan or a non-empty directory; `run` resumes from it.
  Other parameters need a new output directory, so there is no `--restart`.
- There is no `--lossless` option: no use for lossless tiles came up.

## Projection and tiles

In base-level pixels, for a facet of W x H tiles:

```text
px = (x - y + H) * 22                     u = px / 22 - H,   v = (py - Z_TOP) / 22
py = (x + y) * 22 - 4z + Z_TOP            x = floor((u + v) / 2),   y = floor((v - u) / 2)      (z = 0)
```

- `Z_TOP` is 4 * 127 plus the tallest static sprite, rounded up to 64 px. Britannia's tallest static is 591 px, so
  `Z_TOP` is 1152 and the box is 247,808 x 249,472 px: 10 levels, 0 to 9.
- Frame (i, j), id `f{i:04}_{j:04}`, keeps 4096 x 4096 px (8 tiles of 512 a side) and is rendered with a 32 px margin
  that the tool crops. One frame gives the tiles of the four highest levels; the lowest of those is also kept lossless
  and the rest of the pyramid is built from it.
- A frame is planned when a separating-axis test finds that its kept area can show the ground diamond moved up by
  `Z_TOP` or down by the bottom margin: 1,815 frames for Britannia. Tiles that would be all black are not written.

## Contract for the renderer session

1. **Activation.** `DYNAMAPPER_EXPORT_JOB=<absolute path of job.toml>`. A bad job exits with code 2 before a window
   opens. The window is created hidden, the preset is applied to the settings in memory only, and nothing is saved.
2. **Job.** The tool writes it, the renderer reads it strictly:

   ```toml
   format_version = 1
   facet = 0
   map_width_tiles = 7168
   map_height_tiles = 4096
   texture_source = "cc"          # or "ec"
   tile_half_width_px = 22        # the projection, repeated so that a mismatch is refused
   z_step_px = 4
   z_top_px = 1152
   frame_size_px = 4160           # margin included; even, and at most 8192 less a 44 px pad on each side
   frame_margin_px = 32           # cropped by the tool
   spool_dir = "/abs/out/spool"   # must exist
   max_spool_frames = 2

   [[frames]]                     # in render order
   id = "f0021_0000"              # a plain file name
   left_px = 85984                # top-left of the rendered frame in base-level pixels; may be negative
   top_px = -32
   ```

3. **Preset.** Every static drawn, effect-only items as sprites, hidden multi parts and caves not shown; no player,
   cursor, highlight or overlay; lights, fog and anti-aliasing off; animated statics, water and every
   `globals.time` material held at t = 0; orthographic camera at zoom 1. Daylight is the `afternoon` period of the
   style's preset: Classic's for `cc`, UOD-Painterly's for `ec`.
4. **Placement.** The base-level pixels above. The camera looks at a whole tile, so every frame rasterises the same
   camera-relative geometry and only the cut moves. The sidecar names one tile and the pixel of its top vertex, and
   both programs check it against their own projection.
5. **Readiness.** Every chunk of the frame's footprint is built, land and art uploads are idle, no pipeline waits to
   compile, and all of it holds unchanged for 3 frames (`READY_STABLE_FRAMES`). The frame is then captured until two
   captures in a row are byte-identical: without that the first frame after the switch to the offscreen target came
   out black. The footprint is the frame's z = 0 ground widened by `(z_top + 512) / 22 + 1` tiles, so tall statics
   standing outside the frame are drawn. Statics without art in the package are drawn as nothing and counted in a
   warning. A frame not ready within 180 s fails and names what it still waits for.
6. **Output.** `<spool>/<id>.rgba` (raw RGBA8, rows top to bottom), then the sidecar `<spool>/<id>.toml`. Each is
   written as `*.tmp` and renamed; the sidecar comes last and is the commit marker.

   ```toml
   format_version = 1
   id = "f0021_0000"
   left_px = 85984              # as in the job
   top_px = -32
   width_px = 4160
   height_px = 4160
   check_tile = [10, 20]        # a tile in the frame
   check_tile_px = [89892, 1812] # its top vertex at z = 0, in base-level pixels
   render_ms = 850
   packages = [{ name = "map0.uddp", hash64 = "0x0123456789abcdef" }]   # every package used
   ```

   The tool writes the frame's tiles, appends the id to `state/frames.done`, then deletes the `.rgba` and the
   `.toml`. Every frame must list the same packages as the first.
7. **Back-pressure.** The renderer waits while the spool holds `max_spool_frames` sidecars (about 140 MB).
8. **Determinism.** The same rectangle gives the same bytes, whatever frame came before.
9. **Exit.** 0 after the last frame, 1 on a frame error. `run` treats an exit with frames missing as an error, and a
   rerun resumes.

## Why neighbouring frames match

- **Absolute coordinates times the combined matrix lose low bits.** At map coordinates in the thousands the product
  rounds while it cancels the camera's translation, so interpolated values and texel choice jitter with the camera.
  `camera_relative_world_to_clip` (`dynamapper/assets/shaders/world/projection.wesl`) subtracts the camera from the
  anchor first and adds the small local offset after. A new world shader must project through it. Doing the same for
  the priority depth changed no pixel.
- **The same function rounds screen positions to 1/64 px.** UO geometry lands on whole pixels at zoom 1, and a vertex a
  hair below a pixel corner flipped the ties along shared edges with the camera. In two Classic frames overlapping by
  512 px this cut the differing pixels from 1,883 to 82; the last 82 were one-pixel overlaps of flat water and road
  quads, and the pair became exact. That was on 2026-11-01. The depth rule has changed since
  ([DEPTH_SCALE_AND_KR_CLIENT.md](../../dev_wiki/rendering/DEPTH_SCALE_AND_KR_CLIENT.md#the-rule)) and no later overlap
  test is recorded.
- **EC water reflections cannot match.** They follow the camera focus (`ec_liquid_camera_reflection_uv`), so 10 % of
  the water differed in the overlap of two EC frames.
- **Unexplained:** at x of about 7000 the ground-art carpet of a road differed on its tile seams in up to 0.13 % of the
  pixels, and EC stone floors by single levels, probably from linear filtering of rounded attributes.

To test a change, run `webmap-export-cli pilot` against a control socket: it captures four overlapping views and
reports the differing pixels. In the finished export, the step across a frame edge is the same as across a tile edge
inside a frame (means 0.39 and 0.40 levels over 4,000 random level-9 pairs).

## Classic export of facet 0

1,815 frames, of which 143 lie outside the map and write no tile. 81 minutes on one GPU, about 3 s of render and 1.8 s
of encoding per land frame. 9.6 GB:

| Level | Tiles | Size |
| --- | ---: | ---: |
| 9 (full resolution) | 96,159 | 7.4 GB |
| 8 | 24,574 | 1.5 GB |
| 7 | 6,356 | 252 MB |
| 6 | 1,672 | 38 MB |
| 5 | 450 | 9.2 MB |
| 4 | 128 | 2.7 MB |
| 0–3 | 57 | 1.2 MB |

## JPEG XL, WebP and AVIF (measured)

Eleven 512 x 512 crops of renderer captures (Classic town, KR forest, snow, lava, coast, swamp, dock, bridge, road),
with libwebp 1.6.0, libjxl 0.12.0 and avifenc 1.4.2 (aom 3.13.3, 4:4:4, speed 6). ΔE2000 is the mean over dark,
saturated pixels (largest channel 16 to 128, saturation at least 0.5); maximum errors are per channel, in 8-bit levels.

| Setting | bpp | SSIMULACRA2 mean / min | ΔE2000 | Max error R / G / B |
| --- | --- | --- | --- | --- |
| **WebP m4 sharp YUV q85 (used)** | **1.571** | **74.9 / 65.7** | 2.12 | 98 / 55 / 144 |
| WebP m4 sharp YUV q90 | 2.208 | 81.5 / 76.7 | 1.89 | 97 / 53 / 144 |
| WebP m4 sharp YUV q95 | 3.184 | 87.0 / 84.2 | 1.68 | 97 / 51 / 145 |
| JPEG XL e3 d1.5 | 1.230 | 75.7 / 69.2 | 2.47 | 114 / 65 / 162 |
| JPEG XL e3 d0.5 | 3.071 | 89.9 / 87.1 | 1.71 | 79 / 34 / 130 |
| AVIF q70 | 1.303 | 76.2 / 69.3 | 2.13 | 74 / 47 / 116 |
| AVIF q90 | 2.777 | 88.2 / 85.4 | 1.47 | 35 / 19 / 47 |
| WebP lossless (m4, exact) | 7.052 | lossless | 0 | 0 |
| JPEG XL lossless e7 | 8.214 | lossless | 0 | 0 |

- **JPEG XL** is 22–34 % smaller at the same SSIMULACRA2, but its XYB colour space tints saturated dark colours at any
  distance: water whose red is 0 decodes to 2.1–2.5 on average, against about 0.4 for WebP and AVIF. Without XYB the
  tint goes, but red keeps an error floor (largest error 44–45) at every distance, effort 7 breaks (SSIMULACRA2 minimum
  19.6) and the size advantage is lost. Edge did not decode it in October 2026; Chrome does from 155, Firefox from 158,
  Safari from 17.
- **WebP's limit** is the 4:2:0 chroma of 1-px colour edges: an error of about 97 in red and 144 in blue that no quality
  removes. Without sharp YUV it tops out at 81 / 71 even at q95. Method 6 saves 3–4 % for 2.5 times the encode time.
- **AVIF 4:4:4 q90** is the most faithful lossy setting. It costs a new encoder, slow encoding and slightly smoothed
  textures. It decodes 1.3–2.1 times slower than WebP.
- **Lossless WebP** beats lossless JPEG XL on this art in size and in encode and decode time.

Disk for Britannia, scaled by the bpp ratio from an estimate of 6–9 GB for q85 (the real export took 9.6 GB):

| Format | Disk |
| --- | --- |
| WebP sharp YUV q85 | 6–9 GB |
| AVIF 4:4:4 q90 | 11–16 GB |
| WebP lossless | 27–40 GB |
| JPEG XL lossless e7 | 31–47 GB |

`libwebp-sys` bundles libwebp and builds it with `cc` alone, without cmake or bindgen. The `webp` crate is not used
because its last release pinned an older libwebp.

## Limits

- **EC reflections follow the camera**, so EC frames differ on water where they overlap. Whether an export uses a fixed
  reflection point or no reflections is the user's open decision (`docs/TODO.md`).
- **Two looks only:** Classic for `cc`, UOD-Painterly for `ec`, both in the afternoon. The preset comes from the
  effective shader presets, so a user's own `land.toml` changes the export.
- The Classic export has not had a broad visual acceptance beyond Britain and the seam statistics.
- The tiles are renders of EA's art; whether and where to publish them is the user's call.
