# Rules for a sub-agent of this repository

Read this in full before your first command. Each rule is here because somebody lost hours without it.

**Set-up**
- Work only in your own git worktree. First run `git merge --ff-only dev`, unless your task names another base: new
  worktrees start from `main`, which is far behind.
- Read `AGENTS.md` and `ENGINEERING.md`, then the notes in `docs/agent_notes/` about your subject.
- Write temporary files only in the scratch folder your task names, under
  `/home/claudio/rust-target/uodynamapper-scratch/`. Never in `/tmp`.

**Code**
- Named constants, no magic numbers. Keep existing comments; update them when they become wrong.
- Never run `cargo fmt`, `rustfmt` or `cargo clippy`. Run `just bevy-lint` after touching a Bevy plugin or system.
- `dynamapper` has no library: `cargo test -p dynamapper --bin dynamapper FILTER`.
- Prefer code that is easy to maintain over a small speed-up: no duplicated paths, extra shader variants or narrow
  special cases. If one seems necessary, measure what it gains over the general way and report both.
- Don't change a file format or the schema of a hand-written settings file. Propose it in your report.

**Runs** (`skills/shared-machine-runs/SKILL.md`)
- Builds and tests go through `skills/shared-machine-runs/scripts/lowprio.sh`. Don't set `CARGO_TARGET_DIR`.
- The renderer skills' scripts take the locks themselves. Anything else that opens a window or is timed runs through
  `shared_machine.py run`. Timing marker outside, preview lock inside, each for one run.
- Every window goes to KDE "Desktop 4" through `skills/kde-x11-preview`, with copies of the settings and cache. Never
  touch the user's windows, desktop or saved settings.
- Use windows of at most 1900x1100: larger ones come up maximized, at another size.
- Discard the first capture of a launch and of every switch.
- `/home/claudio/test/uddp/` and `/mnt/dati/_proj_local/_uo_clients/` are read only. Never execute a client's program.
- Time release builds with the shipped features. Don't poll the control socket's `status` while you time: use
  `frame_times`.
- If the system kills a job, or the disk falls under 10 GiB, stop and report.

**Visual changes**
- Record a baseline before and compare after with the regression harness, in all four styles: Classic, Enhanced, KR-like
  and UOD-Painterly. Add a fixture for each visual bug you fix.

**Git**
- Never `git reset --hard`, `git clean`, `git stash`, push or merge, unless your task says so.
- Commit once a phase is validated: `git add` the new files, then `git commit --only -- PATHS`. The index may hold
  somebody else's staged work. The message describes the result and ends with the attribution lines your task gives.
- Never commit `.claude/`, scratch files, or anything with the user's personal details.

**Before you report**
- Nothing of yours may still run: `shared_machine.py leftovers --under YOUR-FOLDER --kill`, then `status`.
- Delete your bulky files with `rm`.
- Report the commits, what changed and why, the commands you ran with their results, where the pictures are, what you
  could not check, and your open questions. Say plainly what failed or was skipped. Don't settle a design question by
  guessing: list it.
