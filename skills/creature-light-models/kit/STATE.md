# What is settled, and what waits

As of 2027-01-02. HANDOFF.md says what to do; this page says where the whole work stands. **Nothing here stops you.**

## Settled, and in the game's packing tool

The order of work on one frame. All of it is a calculation, without a network:

1. **Burnt colour rebuilt** from the body's own paint (here: train/scripts/repair.py). On 42 real creatures with a known answer the colour error falls from 6.78 to 3.86; the mix alone reaches 6.00.
2. **Evening with the mix** (here: data/mix; with step 1 in front of it: train/scripts/classic.py). The defaults are detail=0, iters=0.5 and free_grey=1, and free_grey=0 for people. The game's version also keeps white paint white, which this one does not: polar bear, goats and unicorns turn grey here.
3. **Mild darkening** where a body is pale, so that it sits in the scene like a Classic one: L' = L^(1 + 0.28 t), with t going from 0 to 1 as the body's mean lightness (OKLab) goes from .35 to .50.

People, and what they wear, go through none of it. A few creatures are exceptions: some keep their white markings, and those that are lights themselves, or made of metal, are left as they are. For your depth run there are no exceptions: make the maps of all.

**The networks of the first run:** StableNormal turbo and SuperMat were run over all 400 frames of the truth set on a processor. They were also run over one frame of every facing of the real stands, and over the walks of six of them seen from facing 4. Neither beats the mix; the table is in HANDOFF.md. choose.py makes its table only with at least one finished run of models/run.py over the truth set. Your first table without --tuning should show the same figures for mix, source and the other rows without a network, because those are computed on your machine from the same files.

**The mix is newer than in the first kit.** If you find the figure "slow 4.36" for it in an older file, that was the first version. data/sheets still shows that one.

## Waiting

- **Soft shade between limbs** from the steadied depth, 45 % at most. **This needs your depth run.** The user has seen it proposed and has not decided whether the game shall have it; your maps and pictures are what the decision needs.
- **Whether lanterns shall light the creatures** is open. Step 4 gives the figures for that decision. Until then no normal maps for all creatures.
- **Whether a model shall even single difficult creatures** in place of the calculation is open too. The user asked for a table that names, for each creature, the model and the values of its adjustments; the game's repository has the plan (docs/TODO.md, "One Table For The Enhanced Creature Adjustments"). So say for each creature you look at which result is best, not only for the mean.
- **Where the shade is stored** is open: baked into the frames, or as a small brightness map of its own. So deliver the maps as they are, at full size.
