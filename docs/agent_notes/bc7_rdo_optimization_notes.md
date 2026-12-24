# BC7 RDO: speed-ups that did not work

What was tried to make the BC7 rate-distortion pass (`lib/support/uot-texture-codecs/src/bc7/rdo.rs`) faster on the CPU,
and reverted because it was not. Read it before trying one of these again: most look like sure gains. What did pay off
is in [`atlas_page_compression.md`](atlas_page_compression.md), "Making it faster": decoding whole blocks of modes 6 and
4 with AVX2 and a compare per four texels (`bc7/rdo_simd.rs`), a third less CPU time for the same blocks, and the GPU
port.

## Rules

- **An optimization writes exactly the same blocks.** The fixture checksums of the tests and the benchmark prove it. A
  change of the search scope, thresholds, candidate order, ties or defaults is a change of behaviour, and needs a
  quality check of its own. Trade quality for speed only when the maintainer asks for it.
- **Compare with a clean worktree of the same commit,** once with `--rdo-stats` and once without. Several attempts won
  with the counters on and lost without them.
- **The fixtures are synthetic.** On `alpha_mobile_art` mode 7 dominates the decode trials; on real sprite atlases modes
  6 and 4 are nearly all of them. A gain for mode 7 alone is worth little.

```sh
cargo test -p uot-texture-codecs rdo --features bc7-encode -- --nocapture
cargo bench -p uot-texture-codecs --features bc7-encode --bench bc7_encode -- --rdo-case=rdo_default --rdo-stats
```

`--quick` shortens the benchmark. The other cases are `rdo_relative_mix` and `rdo_two_matches`.

## What the attempts teach

- **The bounded decoders mostly stop after the first texels.** Any set-up placed before that exit loses: colour tables,
  palettes, batches.
- **LLVM already does the small things.** Unchecked indexing, hoisted table rows, dropped clamps and unrolled loops
  gained nothing or lost.
- **Copies of a loop per mode, length or option cost more** in code size and registers than the branch they remove.
- **A check that skips rare work costs more than the work,** because it runs on every block.
- **A correctness trap:** `prev_cont_window_ofs` and `prev_rep0_dist` change while the candidates of a block are
  scanned. Whether a candidate may be a REP0 or a continuation is state of the scan, not of the previous block.

## Reverted attempts

Throughput is in blocks a second on the opaque / alpha / mixed fixtures, before → after. "Land" is the opaque fixture.
Where no figure is given, none was recorded.

### Bounded decoders

| Attempt | Result | Why |
|---|---|---|
| Colour tables per subset and weight, up front or after the first texel | slower | set-up wasted by the early exits |
| Endpoint differences (`hi - lo`) computed once, modes 1, 4, 5, 6, 7 | alpha and mixed slower | register pressure |
| Mode 7 palettes decoded first | much slower everywhere, alpha about 451–454 | set-up wasted by the early exits |
| Modes 1 and 7 unrolled by hand | slower overall; mode 7 alone helped one run | code size |
| Without the special first texel of modes 1 and 7 | alpha 38790 → 36338 | the special case pays; keep it |
| Mode 7 tests alpha before colour | alpha 39861 → 40073, neutral | alpha alone seldom ends a trial |
| Mode 6 in batches of four with `wide::i32x4` | 6371.95 / 4777.96 / 15791.86 → 6159.18 / 4626.22 / 14160.62 | later exits, lanes built and summed. True of this form only: the AVX2 decode pays |
| Fixed path specialized by mode and length | faster with counters, not without | code size |

### Candidate loops

| Attempt | Result | Why |
|---|---|---|
| Current block's segments cached for every length and offset | neutral to slower | set-up and stack data |
| Distance-cost rows loaded once per previous block | land better, alpha and mixed worse | the accessors were already cheap |
| Mode test before the copy, at offset 0 | neutral to slower | never fires: `unsupported_modes=0` |
| `max_trial_error`'s zero-scale branch moved to the callers | alpha and mixed slower | the branch only moved, and the code grew |
| `max_trial_error` without its clamp after the rate check | slower | already optimized |
| Table of shifted segment masks | mixed and opaque slightly better, alpha worse | an extra load per candidate |
| Rolling bit windows for the fixed offsets | slower | control flow and registers |
| Relative candidates grouped by source offset | 1511 / 1293 / 3721 → 1421 / 1262 / 3566 | nested slices and a lazy-load branch |
| Relative loop specialized by length | 1512 / 1343 / 3874 → 1507 / 1288 / 3948 | code size on alpha pages |
| Relative rows skipped by their lowest rate | slower | the test per candidate is already cheap |
| Second match: fixed masks and lengths marked dead by rate | opaque 13148 → 11988, alpha 9062 → 8778, mixed a tiny gain | the marks skipped nothing |
| REP0 and continuation tests moved out of the length loop | **the output changed** | the trap above |
| Segment replaced by XOR instead of clear and or | 6301.58 / 4704.93 / 15840.31 → 6053.46 / 4683.63 / 15438.56 | worse code, probably |
| Main loop specialized for no progress callback | 16391 / 12139 / 41170 → 16252–16294 / 12003–12037 / 37343–40411 | the branch was cheap |

### Tables, memory and unsafe code

| Attempt | Result | Why |
|---|---|---|
| Mode histories sized by a counting pass | no gain on pages of 1024 blocks | the pass costs more than the growth |
| Hash table of 8192 entries on the stack | opaque and alpha neutral to better, mixed worse | large stack frame |
| Hash slot without a bounds check | slower | the check was already gone or cheap |
| Distance-cost accessors without bounds checks | slower on all three | the same |

### Smooth and ultrasmooth blocks

| Attempt | Result | Why |
|---|---|---|
| Standard deviation in one pass over the texels | slower | LLVM handles the loop per channel better |
| The same in the seed pass only, scalar | opaque better, alpha and mixed worse | register pressure |
| Interior path without edge tests for the erosion | tiny gains, mixed worse | it tests all nine neighbours, the loop stops early |
| Erosion stops when a pass changes nothing | opaque and alpha worse, mixed flat | comparing every entry costs more than the passes saved |
| Flood fill on linear indices | opaque sharply slower | `%` and `/` for every cell |
| Smooth scales kept from the seed pass | slower on all three | memory traffic |
| Early return for blocks of one colour | alpha 37815 → 34936 | a full read of every block, seldom useful |
| Scale vector allocated after the seed exits | 6301.58 / 4704.93 / 15840.31 → 6278.78 / 4527.64 / 15745.22 | few pages take the exits |
| Blocks without history of their mode skipped early | alpha and mixed much slower | a history lookup per block, few skips |
| The same with a check of the last entry only | slower on all three | few skips |

### The encoder

| Attempt | Result | Why |
|---|---|---|
| Table of weight positions for mode 1 packing | neutral to slower | a gain in the decoder does not carry over |
| Mode 6 SIMD constants kept in a struct | RDO 16582 / 12138 / 40753 → 16454 / 11743 / 39701; encode slower on alpha | register pressure across the helpers |
| Alpha weights of modes 4 and 5 specialized by constants | wide encode 38718 / 159263 / 214367 → 29491 / 104236 / 156449 | code size or lost inlining |
