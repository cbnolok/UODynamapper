---
name: creature-light-models
description: Run and compare neural models on the Enhanced Client's creature frames, offline, on a machine with a Radeon card - set up PyTorch for ROCm, make shade maps with Depth Anything 3 and RIFE, normal and paint maps with StableNormal, SuperMat or Marigold V2, train a small network, and score them against bodies with a known answer. Use when a model for creature light, shade or normals is to be chosen, or its maps are to be made for all creatures.
---

# Models for the light of creature frames

The Enhanced Client's creatures have one hard light painted into their frames. The packer evens it with a calculation;
what it does and why is in [ec_creature_light.md](../../docs/agent_notes/ec_creature_light.md). This skill holds the
study of what neural models could add: soft shade between the limbs, normal maps for moving lights, better colour where
a frame is burnt to white. The models run once, offline. None runs in the game or in the packer.

[kit/](kit/) has the scripts, the instructions and the lists of packages and weights. It works by itself, in a copy
outside the repository.

## What you need

- A Radeon card of 16 GB or more, on Linux or Windows 11. The kit was made for the RX 7900 XTX with 24 GB. **It has run
  on a processor only so far.**
- Disk: about 25 GB for the archive, the environment (35 GB free while it is made), the first weights and the depth run;
  45 GB more if Marigold V2 is tried.
- **The private archive**, `creature-light-private.tar`. The sprites belong to the game's owner and this repository is
  public, so they are not here. If you were not given the archive, ask the user for it. Its README says what it holds.

## Make the work folder

From the root of the checkout; `WORK` is any folder outside it. The repository's files go over the archive's:

```sh
WORK=/path/with/space/creature-models
mkdir -p "$WORK"
tar -xf /path/to/creature-light-private.tar -C "$WORK"
cp -r skills/creature-light-models/kit/. "$WORK/kit/"
```

Then read `$WORK/kit/HANDOFF.md` to the end and follow it. It says what to run, in which order, and how to judge. The
creature export it asks for in step 3d is `../creatures`, seen from the kit folder. `STATE.md` beside it says what is
settled, `LICENCES.md` which models may be used.

## Make the creature export again

Needed only when the archive's `creatures/` is missing or the client was updated. The frames must hold the client's own
light, so they cannot come from an ordinary package, whose creatures are evened. Pack one with the light left in:

```sh
cargo build --release -p udd-conv-cli --bin udd-cli
udd-cli pack pack-ec-mobile-anims --no-creature-light --ecdir "<Enhanced client>" --output <scratch>/client-light/mobile_anim_ec.uddp
cargo build --release -p udd-devtools-cli --features dev-tool-tests,mobile-frames --bin udd-devtools-cli
python3.14 -I -B skills/creature-light-models/kit/depth/export_creatures.py <scratch>/client-light/mobile_anim_ec.uddp "$WORK/creatures"
```

The export needs Python 3.14, newer than the kit's own environment. `--udd-cli` and `--devtools` name the two programs
when they are not in the `PATH`. `--list` only counts. A stopped export goes on with the same command.

## Bring it back

- **Scripts** that you changed or added in the work folder: copy them into `kit/` here and commit them, when they are
  worth keeping. `kit/.gitignore` keeps sprites, weights, environments and results out. Before a commit, look at
  `git status --short skills/creature-light-models`: nothing but text may be listed.
- **Figures and decisions:** into [ec_creature_light.md](../../docs/agent_notes/ec_creature_light.md) ("Dropped", "If a
  neural model is approved"), and into `kit/STATE.md`. Questions for the user go to
  [OPEN_POINTS.md](../../docs/OPEN_POINTS.md).
- **Maps and pictures** stay in the work folder. Hand them to the user; upload nothing.
- **An approved model** reaches the game through the packer: the design is in the note's [If a neural model is
  approved](../../docs/agent_notes/ec_creature_light.md#if-a-neural-model-is-approved).
