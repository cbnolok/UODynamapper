# What may be rendered for training, and what this set used

Pages and licence texts read on 2027-01-01. "Used" means: in the small set of 112 bodies. None of the eight bodies of ../data/truth is in it (train.py refuses their names), nor another model of the same animal from the same source.
What the trained weights are in law was not looked into. The licences below allow the use and the pictures made from the models; CC BY asks for a credit line, which the tool should carry.

## Used

| Source | Licence, where it was read | Used | Size |
|---|---|---|---|
| Made here (scripts/bodies.py, `made:SEED`) | none needed | 60 bodies | - |
| Mesh2Motion, app repository, commit 342da149 | CC0 1.0, file LICENSE-CC0.MD: "All 3d models, blend files, rigs, animations" (the code is MIT) | 28 rigged bodies: 12 animals and monsters, 16 people | 73 MB |
| Mesh2Motion, assets repository, commit 5f5b2342 | CC0 1.0, file LICENSE; CC0-packs/Quaternius/License.txt CC0; CC0-packs/psx-lowpoly/source.txt: Characters PSX by Elbolilloduro, CC0 | animations and rigs for the above, 9 standing models | 206 MB |
| Google Scanned Objects, fuel.gazebosim.org, owner GoogleResearch | CC BY 4.0, in the metadata of each of the files; copyright 2020 Google LLC | 15 toy animals, standing | 143 MB, 13 to 31 MB each unpacked |

Credit line for the scans: "Google Scanned Objects, (c) 2020 Google LLC, CC BY 4.0, https://creativecommons.org/licenses/by/4.0/; rendered with changed colours and poses."

## Left out on purpose

- In Mesh2Motion: models under CC BY-SA or the like (folder 3d-models/CC-SA: bunny, carrot, jay, sintel, sophia; in the app human/variations bunny, jay, sintel, sophia and fox/variations/cat). fetch.sh does not fetch them. Also the fox models (a judging body is a fox), figures named psx-killer (may be film characters), and models without their textures (giraffe, crocodile, iguana).
- In Google Scanned Objects: Schleich_Hereford_Bull, Breyer_Horse_Of_The_Year_2015, Animal_Planet_Foam_2Headed_Dragon, Dino_3: they are judging or tuning bodies of ../data/truth.
- Blender's Human Base Meshes (CC0): in two bodies of ../data/truth.

## For a larger run

| Source | Licence | What | Remarks |
|---|---|---|---|
| Quaternius, quaternius.com | CC0 on the page of each pack | animated: Ultimate Animated Animals 12, Ultimate Monsters 50, Cute Monsters 21, Animated Dinosaurs 6, Farm Animals 7, Animated Monster 4, Easy Enemy 5, Zombies 2, Aliens 2, Animated Fish 7, Cute Fish 52, RPG Characters 6, Animated Characters 52, Modular Men 11, Modular Women 10, Knight 10, Universal Base Characters 22, two animation libraries | FBX, OBJ, glTF, Blend. **A person has to click**: the buttons lead to Google Drive or itch.io, whose rules do not allow scripts. Sizes not read. Mostly few, flat colours: repaint them (the mixer does) |
| Quaternius Bestiary (7 monsters), Fantasy Races (12) | **not CC0**: QAL 1.0, renders in products allowed, no passing on of the models | | usable for training as we read it, but ask first |
| KayKit, github.com/KayKit-Game-Assets | CC0, licence files of Adventurers 1.0 and Skeletons 1.0 | rigged, animated cartoon heroes and skeletons | 24 and 20 MB; big heads, little use here |
| Microsoft Rocketbox, github.com/microsoft/Microsoft-Rocketbox | MIT | 115 rigged people, 417 animations | repository 4.1 GB |
| Infinigen, GitHub | BSD 3-Clause | makes endless creatures (four-footed, birds, fish, snakes, beetles) with fur, rig and a run | the best outside source for shapes; not installed or tried. What it makes is yours |
| Anny (people from parameters), GitHub | Apache 2.0 | endless people | an optional extra is for non-commercial use only: leave it out |
| Objaverse | ODC-By for the list, each object its own (CC BY 721 thousand, CC0 3.5 thousand) | thousands of animated creatures | the uploader's word is the only proof, many are taken from games. Only hand-picked ones |
| OpenGameArt, Poly Pizza | mixed, CC0 and CC BY | | not used: their robots.txt names programs like ours or closes the download address. A person may fetch single models |

Not looked at, from memory not usable: Mixamo (login), SMPL, SMAL and other research bodies (non-commercial), anything taken out of games.
