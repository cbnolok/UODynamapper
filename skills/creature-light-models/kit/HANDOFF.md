# Even light and shade for the creatures: what is left to do on the graphics card

You are an AI coding agent on a computer with an AMD Radeon card. The kit was made for the RX 7900 XTX (24 GB). You know nothing of the study behind this kit. This page tells you all you need. Read it to the end before you run anything. Then read STATE.md (what is settled, what waits) and setup/ROCM.md (the card).

Words used here: a **texel** is one pixel of a sprite. A **box** is the rectangle a frame fills. A **clip** is one action of one creature, seen from five sides; the sides are called **facings** and are numbered 3 to 7 (view-3 to view-7). A **tag** is the name you give to one run; its results lie in a folder of that name. **Evening** means taking the baked light out of a frame. The **mix** is our method for it, without any network.

## The aim

A game has two sets of pictures for its creatures, Classic and Enhanced. They are sprites: small pictures with a transparent ground, 121x121 texels in the mean, up to about 450. A program that draws the game shows both.

- The Enhanced creatures were rendered with one hard light from the upper left. It is baked into the pictures: tops are bright or burnt white, bellies and right sides are dark.
- The Classic creatures have a weak light from the front. They look even, and a painter put soft shade where one limb lies in front of another.

Once, offline, the Enhanced creatures shall get the same: the hard light out, the paint (skin, fur, cloth) kept, soft shade between the limbs. The result goes into the game's data files. No network runs in the game.

## What you are asked to do, in this order

| | Step | Why | Result |
|---|---|---|---|
| 1, 2 | The machine, the weights | | READY |
| **3** | **Depth run: shade between limbs for all creatures** | settled, only the card is missing. The most useful step | one brightness map for every frame |
| 4 | Marigold V2 for normals and paint, against yoso and the mix | small normal maps would let lanterns light the creatures | a table, and a yes or no |
| 5 | Trial of our own small network (train/) | may rebuild burnt colour and even in one go | a table, and a yes or no |
| 6 | Light-removal add-on for Qwen image editing | an option, if time is left | a few pictures and a figure |
| 7 | Write the result | | results/ |

If time is short, do 1 to 3 and 7. "No, this is not better" is a good answer for 4, 5 and 6, if the figures and the pictures show it.

## What the game does today

Since 2027-01-02 the game's packing tool rebuilds burnt colour, evens the light and darkens pale creatures a little, by a calculation made after data/mix and train/scripts/repair.py. It has two things the kit's Python version lacks: white paint stays white, and the clips of standing and walking say how bright a paint usually is. So the evening is solved for now. A model is wanted for what the calculation cannot do (shade between limbs, normals), or where it is clearly better. To judge that, compare with the mix here: over 56 creatures the game's calculation differs from the Python version by 1.1 levels of 255 in the mean; on white creatures it differs by more.

## What is known

Measured on real frames of the two sets:

- Enhanced light: one direction, fixed to the camera, l = (-0.27, +0.82, +0.50); x right, y up, z to the viewer. Brightness = paint * (0.24 + 0.76 * max(n.l, 0)), in linear light.
- Classic light: l = (-0.03, +0.24, +0.97), brightness = paint * (0.5 + 0.5 * max(n.l, 0)).
- In the median Enhanced creature 4.6 % of the texels are burnt out, in the dragon up to 30 %. What is burnt is lost.
- To be done: **379 creatures, 5,649 clips, 270,682 distinct frames, 3,984 megapixels of boxes** (counted). People and everything they wear are left out of all steps: 1,431,808 further frames, whose grey texels are keys for dye colours.

**The truth set.** Eight free 3D bodies were rendered with the measured Enhanced light: 400 frames in data/truth. For these the right answer is known. Two bodies are for tuning (brute, pinto), six for judging (yeti, villager, bull, fox, hydra, tyrant).

**Evening: no network by itself beats the mix.** The six judging bodies; differences in L* (0 to 100) from the right answer; smaller is better, but for step 1 is right:

| Method | slow | fine | all | colour | step | flick | angle |
|---|---|---|---|---|---|---|---|
| source (nothing done) | 7.34 | 4.33 | 11.68 | 2.86 | 1.02 | 3.05 | |
| blind-blur (a cheat: whatever is smooth is divided out, light or paint) | 5.50 | 4.17 | 9.66 | 2.47 | 0.88 | 2.76 | |
| normals (normals guessed without a network) | 4.50 | 3.90 | 7.84 | 2.49 | 0.77 | 2.19 | 29.0 |
| **mix (in data/mix)** | **3.77** | 3.63 | 6.95 | 2.48 | 0.86 | 2.08 | |
| supermat (SuperMat, paint) | 5.31 | 3.29 | 8.11 | 2.66 | 0.75 | 2.15 | |
| supermat+yoso | 5.15 | 3.43 | 7.94 | 2.58 | 0.76 | 2.24 | 18.6 |
| yoso (StableNormal turbo, normals) | 3.89 | 3.67 | 7.60 | 2.50 | 0.96 | 3.07 | 18.6 |
| mix+yoso (from the mix, half of the way to yoso) | 3.44 | 3.61 | 6.65 | 2.46 | 0.90 | 2.17 | |
| true-normals (light divided out with the TRUE normals) | 2.77 | 3.23 | 6.19 | 2.24 | 0.93 | 2.29 | |

- **slow**: unevenness between parts of the body, the fault we want to remove. **fine**: error in the detail. **all**: every error together. **colour**: error in hue and saturation.
- **step**: how much of the paint's own contrast is left, for example a white patch beside a brown one. Below 1 the paint was flattened.
- **flick**: brightness that jumps from frame to frame in a walk.
- **angle**: error of the normals in degrees, median. A flat map has 41.

yoso equals the mix in slow and keeps the paint better, but it flickers. SuperMat takes white fur for light: on the white yeti its slow is 10.45, the mix's 5.78. The pictures of real creatures say the same: SuperMat makes the ogre and the daemon very even, but leaves the dragon's burnt wing white in every frame; yoso turns that wing pale and greenish and leaves bright spots on the daemon's chest; the mix does best there. Half-way from the mix to yoso is a little better than the mix on five of the six bodies. It needs a normal map of every frame, so it is only worth it if step 4 makes normal maps for all frames anyway.

**Shade between limbs: a depth network finds the part edges, nothing else does.** Walk, facings 4 and 5, six judging bodies. P = share of the drawn lines that lie on a true part edge, R = share of the true edges found, F = both in one number, blink = share of lasting edges drawn in only one of two neighbouring frames:

| Source of the lines | P | R | F | blink | flick of the shade |
|---|---|---|---|---|---|
| steps of brightness | .19 | .64 | .30 | | |
| Depth Anything 3 Mono Large, every frame by itself | .74 | .73 | .73 | .17 | .72 |
| **the same, steadied with the neighbouring frames** | **.74** | **.75** | **.74** | **.13** | **.44** |
| the true depth | .96 | .80 | .87 | | |

Steadied means: a second network (RIFE) says where each texel went in the next frame, and the depth steps of neighbouring frames are averaged along that way. Both are in depth/. Standing frames were measured once before, with 14 % of the lines right for brightness, and 81 % right and 55 % of the edges found for Depth Anything 3.

## What is NOT known

- Whether the kit runs on an AMD card, and how fast. It was tested on a processor only.
- How Marigold V2 scores. It has not been run with its real weights yet; they are too large for a run on a processor.
- How large the errors are on real creatures. There is no right answer for those. Only eyes can judge.
- Whether the differences of a few tenths in the tables mean anything: eight bodies, no test of chance.
- Nobody has looked at the models' results on: other actions than walk and stand in motion, mounts, dyed creatures, texture compression, the look inside the game.

## Rules

1. **Work in this folder only**, a copy of the kit outside the game's repository. The game's own code is not touched by this study. Changes of the kit's scripts that are worth keeping go back into the repository at the end, see section 7.
2. **Sprites are read only.** Never change data/ or the export you are given.
3. **Only models whose licence lets us ship the results.** LICENCES.md lists them, and those that are ruled out.
4. **No sprite, and nothing about the user or the project, goes to any online service.** Everything runs on this machine. The network is used for Python packages, weights, and the free 3D models of step 5.
5. **Never trust_remote_code. No pickle files** where safetensors exist, otherwise weights_only. Read a model's code before you run it. The kit's own code keeps to this, and forbids downloads while a model runs.
6. **Tune on the tuning bodies only** (brute, pinto) and on the real creatures ogre, lizardman, horse, daemon, human. Look at the judging bodies' scores once, when your settings are fixed. The other real creatures are for the last look.
7. **Say what you did not test.** Keep measured figures apart from guesses.
8. Ask the user before you change a driver or anything else of the system.

## What is in the kit

| Folder | Content |
|---|---|
| setup/ | ROCM.md, make_env.sh (Python environment for Linux), check.py (tests the card) |
| **depth/** | **step 3.** run.py (the run), score.py (against the truth), look.py (pictures), shade.py (from depth to shade), nets.py and code/ (the two networks) |
| models/ | fetch.py (downloads weights), run.py (makes normal and paint maps), combine.py (averages normals), settings.json |
| choose/ | choose.py: evens the frames with the maps, scores them, makes the table and the pictures |
| bench/ | bench.py: speed of the networks in models/, and hours for all creatures |
| train/ | step 5: our own small network, with a HANDOFF.md of its own |
| data/frames | 16 real creatures. ec-NAME-ACTION is Enhanced, cc-NAME-ACTION is Classic; view-3 to view-7 are five facings |
| data/truth | the truth set with its scorer; read its README.md |
| data/mix, plain, normals | the methods without a network. mix is the one to use |
| data/measure | how the light was measured, and score.py for real creatures |
| data/sheets | older pictures, made with the first version of the mix |
| work/ | made by the scripts; all results land here |

Actions of Enhanced clips: 22 walk, 25 stand. **For people (human, humanf) 22 is a fall; 0 is the walk and 4 the stand.** Classic: 0 walk, 17 stand; animals stand in 2, people in 4.

All commands start in the kit folder and are written for bash. On Windows see setup/ROCM.md. The scripts explain themselves with --help, those of train/scripts in their first lines. Give long runs a log: put `2>&1 | tee -a NAME.log` behind the command. A stopped run goes on, or starts again cleanly, when you repeat its command. To free the card for somebody, make an empty file named PAUSE in the kit folder; the scripts wait before the next batch until you delete it, or for 4 hours at most.

## 1. The machine

Which system is it, which driver? See setup/ROCM.md. Disk: environment 8 GB (35 GB free while installing), weights of step 2 4 GB, for step 4 45 GB more, results of step 3 a few GB.

    bash setup/make_env.sh
    env/bin/python setup/check.py --json work/check.json

Go on only when the last line is READY. ROCM.md says what to try otherwise.

## 2. The weights

They go to weights/, or to the folder named in KIT_WEIGHTS.

    env/bin/python models/fetch.py --list
    env/bin/python models/fetch.py da3mono yoso

## 3. The depth run

**3a. Does the card compute the right thing?** The tuning bodies in two precisions, then the score of both.

    for d in bf16 fp32; do
      env/bin/python depth/run.py --truth --keep --tag t-$d --dtype $d --clips ec-brute-22 ec-pinto-22 --views 4 5
      env/bin/python depth/score.py t-$d
    done

On a processor both gave this line for "steady": line .87 .79 .83, blink .14, shade .89 .85 .87, flick .47. Yours must agree to about .02. If fp32 does and bf16 does not, give `--dtype fp32` in every later command. If neither does, the card or its driver computes wrongly: see ROCM.md, and do not go on.

**3b. Time.** Nothing else may run on the card.

    env/bin/python depth/run.py --time

It runs the walks of five creatures, 96 frames, twice, and counts the second round, because a ROCm card compiles its kernels at the first picture of every size. It prints seconds a frame and the hours for all 270,682 frames. The whole run has about 150 picture sizes, each with up to four batch sizes; that first time comes on top, and the lines of the "warm" round against the "timed" one show how much it is. Try `--batch 8` and `--batch 2` too. A processor needed about 9 seconds a frame, so no guess for the card is given here.

**3c. Look.**

    env/bin/python depth/run.py --keep --clips "ec-*-22" "ec-*-25"
    env/bin/python depth/look.py real ec-ogre-22:4 ec-horse-22:4 ec-daemon-22:4 ec-dragon-22:4 ec-wolf-25:4 ec-troll-22:4

Open work/shade/real/look/sheet.png and the moving pictures beside it. Right: soft shade on the further part only, under the ogre's belly and arm, on the far legs, under the dragon's wing. Small, slim bodies hardly change; that is as expected. Wrong: shade in the middle of one body part, lines along folds or patterns, shade that comes and goes. `look.py ... --threshold 0.5` shows fewer and surer lines; it was .84 right and found .62. The setting in use is 0.35. Write down which creatures look wrong.

**3d. All creatures.** Their export is the folder creatures/ beside the kit, from the same private archive: 5,649 clips in the form of data/frames, 4.8 GB, without people and worn items, with the client's own light. If it is missing, ask the user for it and do steps 4 and 5 meanwhile; the repository's skills/creature-light-models/SKILL.md says how it is made.

    env/bin/python depth/run.py --root ../creatures --tag all 2>&1 | tee -a depth.log

It writes work/shade/all/CLIP/view-N/NNN.png: one byte a texel, 0 no shade, 255 full shade, the size of the sprite. Nobody has to apply it here; the game would use it in linear light as paint * (1 - 0.45 * value / 255). Afterwards check that the number of PNG files equals the number in the export (270,577: the client itself skips 105 of the 270,682 counted frames, all of body 1253, a dressed knight and the one person in the export), and look at ten creatures you have not seen before (their stand is clip ec-bNUMBER-25 if it exists).

Why whole clips and not single frames: the steadying needs the neighbours. run.py also finds out whether a clip repeats (a walk) or ends (a fall), and then does not join the end to the start.

## 4. Marigold V2 for normals and paint

The use: **small normal maps, a quarter of the size in each direction, so that lanterns can light the creatures in the game.** In a test with moving light on the judging bodies, such maps from yoso halved the error against one brightness for the whole sprite: 9.2 to 4.4 for far lights, 7.5 to 3.8 for near lamps. Small true normals reach about 3 for far lights, so better normals are worth something.

To beat: yoso's angle, 16.0 degrees on the tuning bodies and 18.6 on the judging ones; for the paint, the mix's slow, 4.13 on the tuning bodies and 3.77 on the judging ones, at its step or better.

    bash setup/make_env.sh --4bit
    env/bin/python models/fetch.py marigold-v2-normals marigold-v2-albedo
    env/bin/python models/run.py yoso --batch 8 --clips "ec-brute-*" "ec-pinto-*"
    env/bin/python models/run.py marigold-v2-normals --batch 1 --clips "ec-brute-*" "ec-pinto-*"
    env/bin/python models/run.py marigold-v2-albedo --batch 1 --clips "ec-brute-*" "ec-pinto-*"
    env/bin/python choose/choose.py yoso marigold-v2-normals marigold-v2-albedo mix+yoso mix+marigold-v2-normals --tuning

The table is work/choose/tuning/table.md. 45 GB of weights, 20 billion parameters. The directions of Marigold V2's normals are not known; choose.py finds them on the tuning bodies, so run those first. Check the card with yoso before: `--dtype fp32` with another --tag must give almost the same angle. yoso's maps are right when they are mostly blue violet, greener towards upper edges, pink towards right edges.

If Marigold V2 wins on the tuning bodies, run it and yoso on all bodies (leave --clips away) and once `choose.py` without --tuning. Then the real creatures, and the time:

    env/bin/python models/run.py marigold-v2-normals --real --batch 1 --clips stand walk
    env/bin/python choose/choose.py marigold-v2-normals --no-table --walk ogre horse daemon dragon
    env/bin/python bench/bench.py yoso marigold-v2-normals --batches 1 4 8

bench.py prints the hours for all creatures. 10 ms a frame are 0.75 hours, 1 second a frame is 3 days. If Marigold V2 is better but too slow, say so; its maps could teach a small network, which is a separate task. **Do not run normals for all creatures**: first the user decides whether lanterns shall light them.

choose.py knows more forms: PAINT+NORMALS takes the paint of one run and the soft light of another; TAG:normals:0.7 changes the smoothing; mix+TAG@0.3 goes only 30 % of the way from the mix. The other networks of the first round (lotus, marigold-normals, iid, normalcrafter, david, delight) still have runners, but nothing asks for them now.

## 5. Our own small network

Read train/HANDOFF.md; it has the commands. In short: it gets a frame and the result of our procedural way (burnt colour rebuilt, then the mix) and corrects it. Trials on a processor, far too short, gave on the judging bodies slow 3.08 and all 5.93, better than the mix, but step .75, and on real burnt frames with a known answer 4.10 where rebuilding has 3.86. First the speed test, then 10,000 steps, then the two changes named there. It is worth keeping only when **all** of this holds: step at least .84 and slow under 3.77 on the judging bodies, under 3.86 in the known-answer test (3.86 is what rebuilding reaches without a network; in train/, run `../env/bin/python -B known/known.py res/known.json --runs hint=runs/hint,mine=runs/BEST`; its frames, 42 real creatures, come with the private archive in train/known/frames), and real creatures that look at least as good.

## 6. Light removal with Qwen image editing (an option)

Add-ons exist for the image editor Qwen-Image-Edit that repaint a picture "without its light". Nobody here has run one. The entry light-removal of models/fetch.py has two versions of one for the base that step 4 downloads (Apache-2.0). There is **no runner**. You would write one after the class MarigoldV2 in models/nets.py, which loads the same base in 4 bit and puts such an add-on in; the editor also needs its text encoder, which is not in models/manifest.json.

If you try it: never use the repainted pixels, because the editor invents detail. Use only the smooth brightness ratio between its picture and the original, as recipes.py does with a paint map, and score it like one. Two tuning bodies first. Stop when it is not clearly better than the mix there.

## 7. How the results come back

Make a folder results/ with:

- RESULTS.md, one page. First the answers: does the depth run look right, and on which creatures not; is Marigold V2 better than yoso; is our own network worth keeping. Then the tables, seconds a frame, hours, the exact commands, what failed, what was not tested.
- the folder work/shade/all (the maps of all creatures) with its config.json and log.jsonl, and the pictures of work/shade/real/look
- table.md, table.json, sheet.png and the walk pictures of work/choose, and those of work/choose/tuning
- work/check.json, work/bench/results.jsonl, config.json and signs.json of each run in work/maps
- net.pt and log.tsv of each run in train/runs that you made, and the files of train/res
- every file of the kit that you changed

No weights, no environment. The sprites in it are not public: hand the folder to the user, do not upload it.

If your session also works on the game's repository, bring the kit's changed scripts and the figures back as skills/creature-light-models/SKILL.md says ("Bring it back"). Only text goes there, never a sprite.

## How to judge

1. **Truth set first**, the block "judging" of the table. Read slow together with step, colour and flick. A method wins when slow is clearly lower than the mix's, step is not lower, and colour and flick are not higher.
2. Look at each body, not only at the mean. A method that is best on five and ruins the sixth is not good.
3. **Then the pictures of real creatures.** White stays white, horns stay ivory, stripes and patches keep their contrast? Blotches, grey veils, bright outlines? Does the walk flicker?
4. **Never trust evenness alone.** A blind blur is very even. A grey blob would be perfectly even.
5. If two methods are close, take the simpler and faster one.

## What was dropped, and why

Do not spend time on these again.

- **SuperMat and Marigold IID for the paint:** take white fur for light, flatten patches.
- **Lines from normals or from brightness:** a normal map does not hold the overlap of two parts; lines from it look like cracks in the skin.
- **Video Depth Anything Small** instead of steadying: F .51 against .74. Motion as a finder of edges: weaker than depth.
- **Depth Anything V2 Base and Large, DA3 Giant and Nested:** non-commercial. DA3-LARGE-1.1: its licence statements contradict each other. V2 Small is free but finds fewer edges (F .51 against .65, standing).
- **Burnt colour borrowed from an older set of pictures of the same creatures:** colour error 6.5 after evening, against 3.5 for rebuilding it from the body's own paint (23 creatures). Taking it from other frames of the same creature changes next to nothing (3.86 against 3.91, 7 bodies).
- **Three to six stored light pictures per frame** for moving light: no better than normals, and worse for near lamps. Polynomial light maps need photographs under many lights; we have one.
- **Less saturation for all, or hues shifted from shadow to light:** the measured colours of the two sets do not support it. Palettes taken over from Classic suit some creatures and spoil others.
- **Networks without weights or with closed licences** (Light the Sprite, UniRelight, RGB-X, add-ons for FLUX): LICENCES.md.
