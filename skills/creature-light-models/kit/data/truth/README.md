# Rendered test set with known truth

Eight textured bodies rendered with the light measured on the client's Enhanced frames. For every frame the paint, the normals, the shading and the same body under the Classic light are known. 400 frames: 8 bodies x 5 facings (3 to 7) x (8 walk + 2 stand).

## Split

- **Tuning: brute, pinto.** Choose parameters on these only.
- **Judging: yeti, villager, bull, fox, hydra, tyrant.** Look at their scores once a method is fixed, and quote these.

| Body | What it is | Height, texels (median) | What it tests |
|---|---|---|---|
| brute | bulky humanoid, big belly, warts, white war paint on orange skin, dark fur skirt | 98 | pale beside dark paint, folds, shine on the bracers |
| pinto | horse, white patches on brown | 85 | patterned fur, thin legs |
| yeti | bulky humanoid with antlers, white fur, dark hands and feet | 112 | pale fur, strands, thin parts |
| villager | person in a plaid tunic | 70 | small patterned cloth, shiny boots |
| bull | red and white cattle | 86 | large pale and dark patches |
| fox | orange, white tail tip, dark legs | 85 | tail, displaced fur |
| hydra | dragon, two heads, wings, tail | 108 | wings, strong gloss, saturated blue |
| tyrant | two-legged saurian, striped | 97 | long tail, strong gloss |

## Files

- `frames/ec-<name>-22` (walk) and `-25` (stand): `manifest.json` and `view-N/NNN.png`, RGBA, 8 bit sRGB, the same form as `../frames`. One 256 colour palette per clip, as in the client's files.
- `maps/<clip>/view-N/NNN.<map>.png`, same size and pivot:

| Map | Content |
|---|---|
| `albedo` | paint, RGBA, 8 bit sRGB, alpha of the frame |
| `classic` | the body under the Classic light, no gloss, not clipped, RGBA, 8 bit sRGB |
| `normal` | RGB = n * 0.5 + 0.5, x right, y up, z to the viewer; (0, 0, 1) outside the body |
| `shade` | Enhanced light with shadows, exposure included, 16 bit grey, linear, 16384 = 1.0 |
| `gloss` | shine added to all three channels, exposure included, same encoding |
| `cshade` | Classic light, same encoding |

  Enhanced frame before clipping, linear light = albedo * shade + gloss. Classic = albedo * cshade. Rebuilt so, four frames differ from the files by 1.1 to 2.3 levels of 255 on average (palette and rounding).
- `basis/`: the light in separate parts at texel size; `scripts/compose.py` mixes frames and maps from it in 16 s, so light, exposure and gloss can change without rendering.
- `sheets/`: `all-<name>.png` every frame, a row for each facing, the walk then the stand; `maps-*.png` frame, paint, normals, Classic.
- `scripts/`: what made the set and its reference scores. The body models and the rendered layers are not in this kit (sources and hashes in LICENCES.md), so new bodies or poses cannot be rendered from it.

## Camera and light

- Orthographic, pitch 45 degrees, facing N turned by 45 * (N - 3) degrees, 1 texel = 1 unit.
- Enhanced: l = (-0.27, 0.82, 0.50), key 0.76, ambient 0.24, fixed to the camera. Exposure 1.5 to 2.3 and gloss per body: `LOOK` in compose.py.
- Classic: l = (-0.03, 0.24, 0.97), key 0.5, ambient 0.5. The client's response runs from 0.54-0.6 to 0.94; here from 0.53 to 0.93.
- Suns 14 degrees wide (soft shadows), white sky with occlusion as ambient, no bounced light. Light is mixed in linear light.

## Scorer

From the `data` folder (choose/choose.py of the kit runs it for you):

    OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 python -B truth/score_truth.py RESULT_ROOT [--normals DIR] [--albedo DIR] [--set tuning|judging|all] [--partial] [--json out.json]

About 10 s with 4 processes. It needs only numpy, scipy and pillow, plus `measure/common.py`, `measures.py` and `score.py` beside this folder. The columns are explained at the top of the script. It exits with 1 when a frame is missing, has the wrong size, or alpha was changed, and names the `--signs` to use when an axis of the normals is mirrored.

`step` is empty for hydra and tyrant: they have no two paint areas that differ enough. Read `slow` first, then make sure that `fine`, `colour` and `flick` are not above the source's and that `step` stays near 1. **`slow` alone can be cheated:** squeezing the contrast lowers it from 7.7 to 6.2, and only `step` (0.46) shows the damage.

### Reference scores, mean of all eight

| Evened frames | slow | fine | all | colour | step | flick |
|---|---|---|---|---|---|---|
| the source itself | 7.66 | 4.16 | 11.94 | 2.87 | 0.96 | 3.07 |
| the truth | 0 | 0 | 0 | 0 | 1.00 | 0 |
| truth at half brightness | 0.01 | 0.10 | 0.11 | 0.34 | 1.00 | 0.07 |
| truth, 10 % random brightness per frame | 2.18 | 0.18 | 2.21 | 0.56 | 1.00 | 3.14 |
| blur, sigma 2 texels | 7.37 | 4.38 | 11.49 | 4.42 | 0.45 | 2.52 |
| 70 % of the slow light and paint removed blindly | 6.72 | 4.06 | 10.43 | 2.64 | 0.86 | 2.83 |
| the same with the width of the scorer and the brightness of ../normals (`scripts/blind_blur.py`; blind-blur in choose.py) | 5.63 | 4.04 | 9.71 | 2.50 | 0.86 | 2.76 |
| darker at the top, brighter at the bottom | 7.64 | 4.08 | 11.53 | 2.88 | 0.94 | 3.12 |
| contrast squeezed | 6.15 | 3.16 | 9.10 | 2.57 | 0.46 | 1.70 |
| ../plain, unchanged | 5.31 | 4.16 | 9.34 | 3.31 | 0.91 | 2.74 |
| ../normals, unchanged | 4.62 | 3.83 | 8.01 | 2.46 | 0.74 | 2.23 |
| light divided out with the TRUE normals | 2.84 | 3.16 | 6.20 | 2.24 | 0.91 | 2.33 |
| TRUE paint and normals, no shadows | 0.97 | 1.26 | 2.42 | 0.61 | 1.01 | 0.81 |

"With the TRUE normals" is what a perfect normal map gives when nothing else is known: burnt texels, cast shadows and gloss remain. Source on tuning / judging: slow 8.63 / 7.34.

| Normals, degrees | median | p90 | slow |
|---|---|---|---|
| facing the viewer | 41.2 | 61.6 | 36.3 |
| dome over the silhouette | 30.2 | 55.6 | 24.4 |
| ../normals, unchanged | 28.3 | 49.7 | 23.4 |
| y mirrored truth (reported as a fault) | 48.5 | 94.2 | 45.5 |

| Paint | si % | siF % | aL |
|---|---|---|---|
| the source as paint | 51.2 | 50.2 | 15.0 |
| one grey | 52.9 | 52.7 | 13.9 |

## Running methods on it

From the `data` folder; networks are run with `models/run.py` and scored with `choose/choose.py` of the kit.

    python -B plain/apply.py OUT truth/frames/ec-* --jobs 4
    python -B normals/apply.py truth/frames/ec-* --out OUT --normals
    python -B truth/score_truth.py --normals OUT --partial --set tuning

Evenness on real creatures (8.29 for the mix, 6.37 for the blind blur) is the column `equal` of `measure/score.py`. In bash:

    H=$(for n in orc troll ettin lich bear wolf cow dragon gargoyle4 wyrm; do echo frames/ec-$n-25 frames/ec-$n-22; done; echo frames/ec-humanf-4 frames/ec-humanf-0)
    python -B mix/apply.py OUT/mix $H
    python -B normals/apply.py $H --out OUT/normals
    python -B truth/scripts/blind_blur.py OUT/blind-blur OUT/normals $H
    python -B measure/score.py OUT/mix --held
    python -B measure/score.py OUT/blind-blur --held

The signs after `=` bring the model's axes to x right, y up, z to the viewer (YOSO: -1,1,1). Without RESULT_ROOT only normals or paint are scored.

## How it was built

The first two commands need Blender, the body models and the package OpenEXR, which are not here. `compose.py` works from `basis/`.

    blender -b --factory-startup --disable-autoexec -t 4 --python truth/scripts/render.py -- NAME truth/exr/NAME walk0,...,stand1 34567 3 32
    python truth/scripts/basis.py NAME      # needs the PyPI package OpenEXR besides numpy, scipy, pillow
    python -B truth/scripts/compose.py [NAME...]
    python -B truth/scripts/stats_final.py            # beside the client's frames
    python -B truth/scripts/lightfit.py enhanced      # or classic: the fit that measured the client's light
    python -B truth/scripts/bad_inputs.py OUT; python -B truth/scripts/ceiling.py OUT

## Limits

- The Enhanced light falls off more from top to bottom than in the client's frames, on bull, yeti and pinto beyond its 90th percentile.
- The paint has about twice the client's slow contrast under the Classic light (9.6 against 4.9 L*), so methods that keep paint steps are favoured a little.
- No black crevices, no drawn dark outline in the Classic truth (the client's outermost texel is nearly black), no BC7.
- The textures of the scans and of the yeti hold some light and shade from their photographs or painting; here it counts as paint.
- Light directions and shares are those measured on the client; a method with the same constants built in gets them exactly right, which it cannot on the real frames.
- Scores are for comparing methods. They do not show how good a method looks on the client's frames.
