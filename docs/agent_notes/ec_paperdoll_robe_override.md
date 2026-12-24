# Enhanced paperdoll: what a robe hides

Which garments the Enhanced client draws under a robe or other dress-layer item, why Dynamapper takes some of them off, and
how that decision was measured. Under a robe the client still draws the shirt, trousers, skirt and chest pieces, in the
order of `WearableRules.kdl` (`uocf::enhanced::paperdoll::WearableRules`). Their 3D frames do not line up with the robe's,
so their edges show at the collar, the sides and the hem.

## The client's rules

- **Chest pieces are always drawn beneath any dress**, at 11900. `chest any` has `override priority=11900` with a
  `belowchest` condition; the client drops that unknown slot, so the override holds without condition.
- **Legs** are hidden only under a few robes (30753; 9859, 9860, 9863, 12217, 12218, 7939), where plate legs are drawn at
  15000. **Feet** are hidden under plate legs 5137 and 5146 and under dress 30753.
- **Arms and abovechest** are 0 under any dress, except epaulets and some abovechest items drawn over it (the tabard 0xA412
  at 18100). Platemail arms 0x1410 (5136) have their own rule and stay, beneath every robe.
- The **skirt** is not hidden under a dress.

Not every dress-layer item is a robe:

| Item | Frame |
|---|---|
| Epaulets 0x9985, 0x9986; parrot epaulets 0xA2CA, 0xA2CB | only the shoulders |
| "Kimono" 0x2681, 0x2682 | a sword at the hip and little else |
| Hakama-shita 0x279C, 0x27E7 | a jacket |
| Tabard 0xA412 | leaves sleeves and legs |
| Wedding dress 0x7821; red dress 0x781E | sleeveless; short |
| Gargish fancy robe 0x4002, 0x4003 | open at the front |
| 0x2042, 0x2043, 0x2050, 0x25EE, 0x25EF, 0x279E, 0x279F, 0x27E9, 0x27EA; 0x2783, 0x27CE on male bodies | none |

## The packed decisions

`pack-ec-paperdoll` (`udd_conv::paperdoll_ec_dress`) draws every garment of the slots torso, legs, skirt, arms, chest and
abovechest with and without each dress-layer item, on the six player bodies. **A garment is kept when it loses 1,600 texels
or more beyond a band of 16 texels from the item's edges, and taken off otherwise.** The result is
`metadata/dress_decisions.bin` of paperdoll_ec.uddp ([formats](../dev_wiki/UDDP_FORMATS.md)); `--report` writes a line per
garment.

- **Why a band.** The plain count does not separate the cases: a robe over plate loses up to about 11k texels at slit,
  collar and cuffs, all near its edges. Beyond the band, robes lost at most 911 texels, and garments left in view at least
  3,033.
- **Why per garment.** Deciding a whole slot by its largest garment took off 458 garments in plain view and kept 2,287 that
  show only an edge. EC 2024 has 372 decisions; 9,770 garments are kept and 51,350 taken off.
- **The grey zone.** 1,118 garments lose 912 to 1,599 texels and are taken off, some of them in view: the shirt 0x1517 under
  the wedding dress (1,531), bone legs 0x1452, 0x1457 under the red dress (1,595), the body sash 0x1541 under the parrot
  epaulets (1,551); under the death shroud up to 1,328. No threshold separates them from robe edges; overrides keep them.
- A garment drawn beneath only in another outfit was not measured and is taken off. One that the packer cannot measure (no
  `tileart.uop` Layer, or no 3D frame for the body, such as the chainmail tunic 0x13BD and leather leggings 0x13C9) stays.

## Dynamapper

`dynamapper/src/content/paperdoll.rs` applies the decisions to both paperdolls, beneath the user's
`PaperdollOverrides.kdl` (`udd_assets::paperdoll_overrides`; the bundled file holds only comments). Only what the client
draws beneath the item is taken off, and a taken-off item counts as not worn: without the plate legs the shoes come back.
The uocf editor keeps the client's rules.

**Precedence:** garment rules (`show items=`, `hide items=`) beat slot rules (`hide "<slot>"`), which beat the stored
decision. Among the covers that apply, the last with a garment rule for the garment decides, else the last with a slot rule;
a cover without rules keeps everything, and one with garment rules alone leaves the rest to earlier covers. Slot rules also
take off garments that the packer could not measure.

**The right-click menu** (`ui/dialogs/paperdoll_menu.rs`) writes such rules for one robe and body into the user's copy,
`cache/runtime_specs/paperdoll/PaperdollOverrides.kdl` (`settings::runtime_specs::SpecFiles`), and keeps the file's
comments. It needs paperdoll_ec.uddp. A user copy that does not decode is neither read nor written: the bundled file applies,
with a warning. The packer and the uocf editor build the bundled files in, so a user's `WearableRules.kdl` changes only
Dynamapper.

**Gump paperdolls** take the decision of the 3D frame for the profile's body, because armour gumps too are wider than a robe
and show an outline at its shoulders and sleeves. Of 17,166 Classic pairs drawn beneath, 10,749 show only edges; the
decisions take off 7,560 of those and 3 in plain view (short tiger pants 0x7825 under the kimono 0x2681, male bodies), or 12
with gumps_ec.uddp.

**Hues** come from hues.uddp alone. Packed from the Enhanced `Hues.uop` it holds all 3,000 tables exactly. Packed from
Classic `hues.mul`, 2,635 hues match the Enhanced table with the linear ramp and 599 with the flat one; the 365 that differ
from the linear ramp are coloured as the Classic client does.

## Measuring again

Ignored tests, on packages named by environment variables:

| Test | Checks | Variables |
|---|---|---|
| `ui::dialogs::paperdoll_ec::measure::the_stored_decisions_take_away_little_outside_the_dress` | the most texels lost beyond the band per outfit (1,551 now, the body sash), with contact sheets | `UDD_PAPERDOLL_EC`, `UDD_TILEMETA`, `UDD_HUES`, `TMPDIR`, `UDD_PAPERDOLL_OVERRIDES` |
| `gump::robe_edges::what_the_gump_paperdolls_show_beneath_a_robe` | the gump counts above | gumps_cc, gumps_ec, paperdoll_ec, tilemeta |
| `paperdoll_ec::tests::the_packed_paperdoll_draws_what_the_editor_composes` | 0 texels differ from the uocf editor | `UDD_HUES`, from the client's `Hues.uop` |
| `udd_conv::hues::client_tables_tests` | the hue tables | |
