# A small network of our own for evening the light: what is here and how to run it

State 2027-01-01. Read ../HANDOFF.md first: it explains the aim, the words and the rules. Everything here works from end to end on a processor; nothing has run on a graphics card. **The networks in runs/ are trials, not for use**: on rendered bodies they beat the way without a network, on real burnt creatures they do not.

One network takes an Enhanced frame and gives: burnt colour rebuilt, the gain to even light, normals, depth, part edges. It learns from 3D bodies rendered in the two measured lights. Two forms: *plain* (frame in, answer out) and *hint* (it also gets the result of the way without a network, rebuilding plus mix, made by scripts/classic.py, and corrects it). **Go on with hint.**

Words: L* = lightness, 0 to 100. Burnt = a channel at 250 or more. slow / fine = the blurred part of the lightness error / the rest. step = how much of the difference between pale and dark paint is kept (1 = all).

## Commands, in order

Run from this folder (train/).

    export PY=$(cd .. && pwd)/env/bin/python

1. **Speed of the card**, a minute: `$PY -B scripts/bench.py cuda` ("cuda" is what PyTorch calls a Radeon too). It prints the hours for 60,000 steps; they replace the guess below.
2. **First run**, with the 112 bodies that are here (data/, no download needed):
   `$PY -B scripts/train.py runs/first --hint --device cuda --train data/train.txt --val data/val.txt --groups 8 --steps 10000 --workers 16`
   `--resume` goes on with a stopped run. If the figures are not numbers, or jump, try `--no-amp` (32 bit).
3. **Scores on the tuning bodies:** `sh scripts/evaluate.sh runs/first`. It prints one line and keeps the table in res/first.txt. To compare: `sh scripts/evaluate.sh runs/hint`, and the way without a network:
   `JOBS=4 $PY -B scripts/classic.py res/classic ../data/truth/frames/ec-brute-* ../data/truth/frames/ec-pinto-*`, then `$PY -B ../data/truth/score_truth.py res/classic --set tuning`.
   On the tuning bodies that way has slow 4.12 and step .73, the trial runs/hint slow 3.75 and step .70.
4. **What to change, one at a time, in this order** (none was tried): a loss on the difference between pale and dark paint (losses() and WEIGHTS in scripts/net.py), because step is the weak point; more weight on burnt texels (`rebuilt` in WEIGHTS), or more strongly burnt samples (`hard` in Bodies, scripts/mixer.py); only then more bodies.
5. **More bodies**, when the error on data/val.txt stays clearly above that of trained-on bodies (`$PY -B scripts/gap.py RUN data/train.txt data/val.txt`). Needs Blender 5.0.0 in the path and `uv pip install --python $PY OpenEXR==3.5.5` (`$PY -m pip install OpenEXR==3.5.5` when the environment was made without uv).
   `sh scripts/fetch.sh` gets the free models: about 480 MB, 612 MB on disk. Then
   `{ cat scripts/small.list; for s in $(seq 1001 1400); do echo made:$s; done; } > data/more.list`
   `sh scripts/render.sh data/more.list 6 --frames 4 --views 4 --samples 12` (6 = Blenders of two threads; goes on where it stopped)
   `ls data/*.npz | xargs -n1 basename -s .npz | grep -vxFf data/val.txt > data/more.txt` and train with `--train data/more.txt --steps 60000`.
6. **The judging bodies, once**, when nothing is to be changed any more: `SET=all sh scripts/evaluate.sh runs/BEST`.
7. **Pictures:** `$PY -B scripts/infer.py runs/BEST res/real ../data/frames/ec-* --device cuda`, then
   `$PY -B scripts/show.py res/real.webp "Enhanced=source,network=res/real" ec-ogre-22:4 ec-horse-22:4 ec-daemon-22:4`. Leave people out of your judgement: the network knows nothing of their dye colours.

Never train on the bodies of ../data/truth (brute, pinto, yeti, villager, bull, fox, hydra, tyrant): train.py refuses their names. Choose settings on data/val.txt and on brute and pinto only.

## When it is worth using

All of: step at least .84 and slow under 3.77 on the judging bodies; under 3.86 in the known-answer test on real burnt frames; and the real creatures look at least as good as with rebuilding plus mix. The known-answer test: `$PY -B known/known.py res/known.json --runs hint=runs/hint,mine=runs/BEST`. The line "rebuilt" of its table shows the figure to beat, 3.86 in the column "all". Its frames, 42 real creatures, come with the private archive and lie in known/frames; without them the script says what is missing. If a run of 60,000 steps misses step or slow, drop the idea and keep the way without a network.

## Measured

Rendered bodies, the six judging ones, mean error in L* (lower is better; step: higher):

| | slow | fine | all | step |
|---|---|---|---|---|
| nothing done | 7.34 | 4.33 | 11.68 | 1.02 |
| rebuilding + mix | 3.77 | 3.59 | 6.94 | **.84** |
| plain network | 3.19 | 2.98 | 6.22 | .70 |
| hint network | **3.08** | **2.94** | **5.93** | .75 |

These bodies were rendered with the same scripts and lights as the training set, which favours the networks.

Known-answer test, 42 real creatures, colour error (dE2000) where the frame was cut: nothing 6.78, mix 6.00, **rebuilding 3.86**, plain 5.92, hint 4.10.

Normals: 22 degrees off (median), a flat guess 41, yoso 18.6. Part edges: F .26 at best against .65 for Depth Anything 3: **no use**, leave them to ../depth.

Held-out bodies (data/val.txt), one run each: 8 training bodies stop at 7.1, 30 reach 5.65, 104 reach 5.50; doing nothing 11.23, rebuilding + mix 7.26. Error left on trained-on bodies 46 %, on held-out ones 49 %: little is learnt by heart.

These runs took 75 minutes each on a processor: 1611 steps (plain), 891 (hint), 12 frames a step, with the small network (0.98 million weights; the default of train.py is 4.3 million). Both were still falling slowly.

Seen in the pictures: the networks take more light off the backs, but the bull's white patch turns grey, and hydra and tyrant come out too pale. On real creatures *plain* paints burnt parts wrongly (sand worm blue-grey, spider whitish); *hint* keeps the rebuilt colour, but horse and ogre are less even than with the mix.

## What a full run needs

Measured on a processor: 1.4 to 2.2 processor-seconds a rendered frame; loader 0.045 processor-seconds a body of four frames, **0.30 with --hint**.

| | frames | rendering, processor-hours | disk | memory |
|---|---|---|---|---|
| 500 bodies, 16 frames each | 8,000 | 3 to 5 | 0.6 GB | 2 GB |
| 2000 bodies | 32,000 | 12 to 20 | 2.3 GB | 8 GB |

A guess, not measured: 0.18 s a step for the larger network with 32 frames of 176 x 176, so about 3 hours for 60,000 steps, good to a factor of 3. With --hint the loader needs about 40 processor-hours for that, so it sets the pace below 16 workers. Number of bodies: 104 were only 0.15 better than 30, so more bodies alone are not shown to help.

## Files

| | |
|---|---|
| data/ | 112 bodies as .npz (1344 frames), train.txt, val.txt, survey.tsv (burnt share of the real creatures, by number) |
| runs/plain, runs/hint | net.pt and log.tsv of the two trials |
| scripts/train.py, net.py, mixer.py | training, network and losses, training pictures mixed anew each time |
| scripts/classic.py, repair.py, even.py | the way without a network: burnt colour rebuilt, then the mix |
| scripts/infer.py, evaluate.sh, show.py, show_samples.py, look.py, gap.py, bench.py | use, scores, pictures, checks |
| known/known.py, known/frames | the known-answer test for burnt colour, and its frames |
| scripts/gen.py, bodies.py, shrink.py, truthmaps.py, render.sh, fetch.sh | rendering of more bodies |

Licences: LICENCES.md. Used: our own made-up bodies, Mesh2Motion (CC0), Google Scanned Objects (CC BY 4.0, **needs its credit line**).
