# Enhanced Client and Kingdom Reborn UOP coverage

What uocf can decode, modify and encode in every UOP of the Enhanced Client (`_Ultima Online Enhanced`, 40 packages) and
the Kingdom Reborn client (`UO - Old KR`, 35 packages), per entry kind. **Every entry can be replaced or added with content
checks, and every typed kind but MP3 has a writer** that is round-trip tested on the shipped files. Raw, without a parser:
shaders, some KR audio text, fonts and a few stray files (OLE, UTF-16 text, PSD, the `MainMisc` binary); Lua and XML have
syntax checks only. The Classic files are in [cc_file_coverage.md](cc_file_coverage.md).

Audited 2026-11-01 from the code and the tests: a "round trip" names the test that asserts it. The entry counts come from
`entry_editor_client_packages::every_shipped_entry_passes_its_own_check`, which classifies every shipped entry by content
and runs its replacement checks on it (292,272 entries of both clients). To run the evidence again:

```sh
C=/mnt/dati/_proj_local/_uo_clients
TMPDIR=<a disk folder, not /tmp> UO_EC_CLIENT_DIR="$C/_Ultima Online Enhanced" UO_KR_CLIENT_DIR="$C/UO - Old KR" \
  cargo test --release -p uocf --test real_files entry_editor_client_packages:: -- --ignored --nocapture
```

## Terms

- **Decode**: *typed* = a reader that gives the entry's fields (or pixels, samples); *raw* = bytes only.
- **Modify**: *editor* = a typed edit (fields, KDL, images) that writes the entry back; *replace* = whole-entry replace or add
  only. Every entry has *replace*: `uocf::enhanced::entry_edit::UopEntryEditor`, `uocf-cli uop replace-entry` and
  `add-entry`, and "Replace file..." in the uocf editor's UOP explorer ([checks](#replacement-checks)).
- **Encode**: *writer* = bytes are produced from the typed form. *RT* = a real-file test asserts that every shipped entry
  decodes and re-encodes byte for byte; *lossy* = within a stated error; *no* = no writer.
- **Package RT**: an unchanged save of the whole package is byte-identical (`SaveLayout::Preserve`), asserted for all 40 EC
  and 34 KR `*.uop` files by `uop_package_unchanged_save::every_enhanced_client_package_saves_unchanged_byte_for_byte` and
  `every_kingdom_reborn_package_saves_unchanged_byte_for_byte`. *Edit RT*: a rewrite changes only the edited entries.

## Coverage table

| Package (EC / KR) | Entry kind (EC / KR count) | Decode | Modify | Encode | Editor view | Modules |
|---|---|---|---|---|---|---|
| AnimationDefinition | item definitions (1,102 / 712) | typed, both dialects | editor (KDL export/import, package rewrite) | writer, RT EC+KR (`animation_definition_editing::every_entry_round_trips_binary_and_kdl`), package RT | Animation definitions (edit, save) | `animation_definition*` |
| AnimationFrame1-6 | AMOU (31,877 / 19,617) | typed (frames, palette, hue mask) | editor (PNG folder import, frame encoder) | writer, RT EC+KR: container, indexed and RGBA paths (`animation_frame_encoding::every_frame_round_trips`), package RT | Animations (export, import) | `animationframe*` |
| AnimationSequence | sequences (370 / 252) | typed, both dialects | editor (frame counts via the frame package writer) | writer, RT EC (`animation_client_entries::animation_sequence_reencodes_every_client_entry`) and KR (`kr_client_files::kr_animation_sequences_reencode_identically`) | Animations | `animation_sequence.rs` |
| Audio | MP3 (1,764 / 1,544) | typed (probe, decode to PCM) | editor (replace/add by id or name, tables) | no MP3 encoder; the stored file is kept as given; package RT EC+KR (`audio_writers`) | Sounds (play, export, replace, add) | `audio/`, `enhanced/audio*.rs` |
| | WAV (1,666 / 0) | typed | editor (any PCM converted with `--convert`) | writer (PCM 16 WAV); package RT | Sounds | same |
| | sound/music CSV (2 / 0) | typed (EC grammar) | editor (rows added with entries) | writer, RT EC (`audio_writers`, the tables rebuild exactly) | Sounds | `enhanced/sound/audio.rs` |
| | KR `audio_sounds.csv`, `audio_effects.csv` (0 / 2) | typed (UOKR.exe's grammar), lookup by server id | replace (parse-checked); `audio add` adds a structure and its effects row for a new server id | writer, RT KR (`audio_client_files`, byte for byte) | UOP explorer (text editor) | `enhanced/sound/kr_audio.rs` |
| | other KR CSV and text (3 / 7) | raw | replace | no | UOP explorer (text editor) | |
| EffectDefinitionCollection | collections (269 / 258) | typed, both dialects, KDL | editor | writer, RT EC (`effects_client_files::effect_definition_collection_round_trip`) and KR (`kr_client_files::kr_effect_collection_entries_reencode_identically`), package RT | Effects (edit, save) | `effect_definition*` |
| EffectTexture | Chaos scripts `.ems` + unnamed (61 / 59) | typed | editor | writer, RT EC (`effects_client_files::chaos_scripts_round_trip`) | Effects (export, import) | `chaos_script/` |
| | NIF (466 / 451) | typed (`gamebryo-nif`, outside uocf) | editor (NIF editor, import) | writer, RT EC (`gamebryo-nif` `real_nifs_round_trip_byte_exact`, 466 NIFs) and KR (`kr_nifs_round_trip_byte_exact`, 451 NIFs, 36,041 blocks) | Effects NIF (edit, export .nif/glTF) | `lib/ec-effects/gamebryo-nif`; replace parse-checked through the caller hook |
| | TGA (238 / 237) | typed (image crate) | replace (also through the effects import); an image converted to the entry's convention | writer ([TGA conventions](#what-an-image-or-a-hue-keeps)), RT EC, EC fp, KR, every entry (`tga_client_encoding`) | Effects, UOP explorer (image; "Replace file..." converts a PNG) | |
| | DDS (62 / 0) | typed | replace | writer (see Texture) | Effects, UOP explorer | `dds_writer.rs` |
| | PSD (2 / 2) | raw | replace | no | none (hex) | low value |
| | package | | editor (entries replaced, added, removed) | edit RT (`effects_client_files::effect_texture_package_rewrite`) | Effects (save) | `effect_texture.rs` |
| GameData | `legacyterrainmap.csv` (1 / 0) | typed (row order kept) | replace (shipped format checked); library edits (`set_route`, `remove_route`) | writer, RT (`terrain_definition_client_files::legacy_terrain_map_csv_writes_back_byte_for_byte`); `check_canonical` names the first line off the shipped format and is the entry editor's check: a replacement must be in the shipped format | UOP explorer (text editor) | `legacy_terrain_map.rs` |
| | other CSV tables (77 / 63, with the Windows-1252 `itemprop.csv`) | generic table (the client's CSV grammar: comments, blank lines, quoted commas, column names); typed `legacycontainers`, `weaponability`, `mobart`, `buffdata` | replace (parse-checked, shape kept: column names, field counts, column kinds, unique ids); library edits (`set_field`, `push_record`) | writer, RT EC+KR (`game_data_client_tables::every_game_data_table_reads_and_writes_back`, byte for byte) | UOP explorer (text editor) | `game_data.rs` |
| | OLE compound file (1 / 1) | raw | replace (kind check) | no | none (hex) | low value |
| Hues | hue bitmaps (3,000 / 3,000) | typed (`EcHueTable::from_bitmap`) | editor (from `hues.mul`: whole package; `--base` keeps an existing package's unedited hues) | writer; by rule 2,635 EC bitmaps byte-identical (`hues_mul_uop_client::linear_ramp_reproduces_ea_hue_data_for_unedited_hues`); on EA's package every unedited hue byte-identical, all 3,000 EC and EC fp with their Classic file, 2,972 KR with Mondain's Legacy (`hues_mul_written_on_an_ea_package_keeps_its_unedited_hues_byte_for_byte`); own packages and EA-based packages convert back to the identical `hues.mul`. An edit made in the Hues view changes only the edited hues' entries (`put_edited_hues`); the bitmap of such a hue is the ramp's, so it loses EA's 8-bit gradient | Hues (edit, save, convert) | `hues.rs`, `hues_mul_uop.rs`, `hues_mul_uop_base.rs` |
| | atlas, swatch DDS (2 / 2) | typed | editor (rebuilt from `hues.mul`) | writer; byte-identical on EA's package when every hue is unedited (EC, EC fp) | Hues | same |
| | `huenames.csv` (1 / 1) | typed (lenient) | editor (from `hues.mul`) | writer; byte-identical on EA's package for EC and EC fp (base lines kept for unedited names) | Hues | same |
| Interface | DDS (1,744 / 809) | typed | editor (`uop replace-texture`: image in, format and mips kept) | writer: headers RT, uncompressed RT, BC lossy within bound (`dds_client_textures`) | UOP explorer (image) | `dds_writer.rs` |
| | TGA gumps (4,445 / 23) | typed (image crate; strict validation) | replace; an image converted to the entry's convention | writer (`tga_writer.rs`), RT EC, EC fp, KR, every entry | UOP explorer (image; "Replace file..." converts a PNG) | |
| | Lua and plain text (129 / 239) | raw (text); Lua syntax-checked (130 / 239 pass, `syntax_client_files`) | replace (Lua parse-checked) | no | UOP explorer (text editor, live syntax error) | |
| | XML (126 / 247) | raw (text); read as TinyXML reads it (126 / 247 pass) | replace (parse-checked) | no | UOP explorer (text editor, live syntax error) | |
| | fonts TrueType/OpenType (32 / 29) | raw (table directory checked) | replace (parse-checked) | no | none (hex) |  |
| | 18-byte 0x0 TGA placeholders, UTF-16 text, OLE, AMOU, JPEG (39 / 3) | raw (AMOU typed, JPEG decoded) | replace (JPEG parse-checked) | no | none (hex) | low value |
| LegacyTerrain (EC) | terrain documents XML (2,723) | typed | editor | writer, RT (`legacy_terrain_client_file::every_document_writes_back_byte_for_byte`), edit RT | Legacy terrain (edit, save) | `legacy_terrain.rs` |
| LegacyTexture | DDS (49,268 / 16,877) | typed | editor (`uop replace-texture`) | writer (see Interface DDS) | UOP explorer (image), Art viewer | `dds_writer.rs`, `textures.rs` |
| LocalizedStrings | string tables (8 / 3; `data/localizedstrings/%03d.cliloc`) | typed (strict UTF-8) | editor (`uocf-cli strings`, KDL) | writer, RT EC and KR, directly and through KDL; the Classic `Cliloc.*` files (same format, 8) too (`string_tables_client_files`), edit RT | Clilocs (edit, save, KDL) | `localized_strings.rs` |
| MainMisc | XML (2 / 2), UTF-16 text (1 / 1), binary (1 / 0) | raw; XML read as TinyXML reads it (2 / 2 pass) | replace (XML parse-checked) | no | UOP explorer (text editor: XML, UTF-16) | |
| MultiCollection | multis (862 / 241) | typed, both dialects | editor (multi editor, KDL) | writer, RT EC (`multi_collection_client_entries::every_multi_reencodes_identically`) and KR (`kr_client_files::kr_multis_reencode_identically`), edit RT | Multis, Multi editor (save) | `multis.rs` |
| | `housing.bin` (1 / 1) | typed, KDL | editor | writer, RT EC (`housing_bin_reserializes_identically_directly_and_through_kdl`) and KR (`kr_client_files::kr_housing_bin_reserializes_identically_directly_and_through_kdl`), both directly and through KDL | Housing (edit, save) | `housing*` |
| Paperdoll | AMOU (2 / 2): the male and female paperdoll image sets (`PaperdollFrameSet` assets 0x40, 0x41; action = gender, number = body or worn item id) | typed (AMOU reader) | replace (parse-checked) | writer, RT EC and KR, container and frames re-encoded (`paperdoll_frame_sets::paperdoll_frame_sets_round_trip`) | Gumps, Paperdoll page (view) | [study](../client_research/ghidra-paperdoll/README.md) |
| Shaders | `.psh`/`.vsh` and unnamed text (12 / 6) | raw (text) | replace (kind check) | no | UOP explorer (text editor) | |
| SystemTextures | TGA (5 / 5), PNG (2 / 2) | typed (image crate) | replace (parse-checked); TGA from an image | TGA writer, RT EC, EC fp, KR | UOP explorer (image) | |
| TerrainDefinition | definitions (201 / 191) | typed, both dialects | editor | writer, RT EC and KR (`terrain_definition_client_files::*_write_back_byte_for_byte`), edit RT | Terrain Def tab and UOP Explorer (edit, save) | `terrain_definition.rs` |
| TerrainTexture, Texture | DDS (37+9,752 / 20+9,348) | typed | editor (`uop replace-texture`) | writer (see Interface DDS) | UOP explorer (image) | `dds_writer.rs`, `textures.rs` |
| facetN, facetNx | sectors (7168 per Britannia facet / KR the same per facet) | typed, both dialects | editor (sector encoder, build from Classic) | writer, RT EC (`facet_client_files::facet_sectors_reencode_identically_and_delimiters_follow_the_rule`) and KR (`kr_facet_client_files::kr_facet_sectors_reencode_identically_and_follow_the_rules`) | Maps view (whole-facet conversion and save, no view of a package; dynamapper renders them). To Kingdom Reborn, a Classic land id without a material in the land map is refused unless a fallback land is given | `facet_*` |
| | data map (1 per package) | typed | editor (written by the facet builder) | writer, RT EC (`facet_client_files::facet_data_maps_reencode_identically`, 10 packages) and KR (`kr_facet_client_files::kr_facet_data_maps_reencode_identically`) | none | `facet_sector.rs` |
| facets (EC) | facet definitions (7) | typed | editor | writer, RT (`facet_client_files::facet_definitions_reencode_identically`) | none | `facet_definition.rs` |
| gumpartLegacyMUL (EC) | Classic gumps (4,342 parse; 34 are 0x0 placeholders) | typed (`decode_uop_gump`, `GumpColors`) | replace (parse-checked); from an image (`UopEntryEditor::replace_image`, `uocf-cli uop replace-image`); MUL <-> UOP repack (`uocf-cli mul-convert`) | writer of the shipped RLE, RT byte for byte on every gump that decodes: EC, EC fp 4,342, Classic 4,422, Classic fp 5,522 UOP entries, 7.0.20 3,164, Mondain's Legacy 2,600, Gold 2,416 `gumpart.mul` slots (`gump_client_encoding::every_shipped_gump_encodes_back`) | Gumps (view); UOP explorer (an image replaces it) | `classic/ui/gump.rs`; `classic/ui/gump_write.rs`, `enhanced/packages/entry_image.rs` |
| string_dictionary | dictionary (1 / 1) | typed | editor (`set_string`; adding; other files name a string by index, so none is removed) | writer, RT EC and KR (`string_tables_client_files::*string_dictionar*`) | String dictionary (edit, save) | `string_dictionary.rs` |
| tileart | records (37,756 / 17,086) | typed, both dialects | editor | writer, RT EC (`tileart_client_records::tileart_reencodes_every_client_record`) and KR (`kr_client_files::kr_tileart_records_reencode_identically`), edit RT | Tile metadata, tileart editor (every field, appearance filters and texture blocks too, the effects as KDL text; save) | `tileart.rs` |
| waypoint | waypoints (1 / 1) | typed | editor | writer, RT EC (`waypoints_client_file::waypoints_reencode_identically`) and KR (`kr_client_files::kr_waypoints_reencode_identically`) | UOP explorer (waypoint editor) | `waypoints.rs` |
| StaticChunk (KR) | static chunks (145) | typed | editor (`apply_to_package`) | writer, RT (`kr_facet_client_files::kr_static_chunks_reencode_identically`) | none | `kr/facet/static_chunk.rs` |
| TileArtLegacy (KR; the TGA sources, never mounted by UOKR.exe, which reads the legacy art from LegacyTexture) | TGA (16,383), placeholder (1) | typed (image crate) | replace (parse-checked); an image converted to the entry's convention | TGA writer, RT KR, every entry | UOP explorer (image; "Replace file..." converts a PNG) | |

`Interface.uop`'s own images lie outside `data/interface/default/textures/gumpart` (the Classic gumps,
[shared formats](cc_ec_shared_uop_formats.md)): under `data/interface/default/icons/*`, `default/textures*`,
`interfacecore/textures*` and `login/textures`. EC has 1,878 in 29 folders, KR 832 in 18, all well-formed DDS or TGA; the
package's 34 empty images are in `gumpart`.

## What an image or a hue keeps

- **TGA.** The writer reads the entry's own convention and writes an image the same way: type 2, 3 or 10, depth, descriptor,
  footer, extension area or EC fp padding, and the RLE packing of the tool that made it. Packings seen: single-pixel raw
  packets (2,750 EC Interface gumps without a footer, 16,026 of KR `TileArtLegacy`), the 3ds max lookahead (5 variants), and
  runs of 3 or more (one `SystemTextures` image).
- **Hues.** `hues.mul` holds only a 5-bit reduction, so 365 EC hue bitmaps cannot be made from it. Written over EA's package
  (`uocf-cli hues mul-to-uop --base`), every unedited hue keeps its bitmap, atlas row, swatch and name line.
- **Classic gumps.** The 34 that do not decode (ids 29, 33, 34, 37, 47, 49, 98, 99, 114-119, 122-141) are 8 zero bytes, the
  slots that every `gumpart.mul` client leaves empty.

## Replacement checks

`UopEntryEditor` (`lib/uocf/src/enhanced/packages/entry_edit.rs`) checks every replaced or added file:

- **Kind**, for all entries and under every policy: the content kind ([`classify_content`]; TGA with trailing bytes counts as
  TGA, BMP with a wrong size field as BMP) must be what the name's extension declares, text for `csv lua txt ems psh vsh`,
  or the current entry's kind.
- **Parse**, where a strict reader exists: a replacement must parse with the reader and dialect that the current entry parses
  with, and keep what that reader asks (`ParseCheck::keeps`; a GameData table keeps its column names, field counts, column
  kinds and unique ids, `game_data::keeps_shape`). An addition must parse with one of its package's readers for its kind. A
  reader for one name or extension also applies to a target given by hash.
- **Caller checks** (`UopEntryEditor::with_check`) run first. The CLI and the uocf editor add the NIF check
  (`gamebryo_nif::read_checked`: the model reads and has no wrong link), so uocf does not depend on `gamebryo-nif`.
- **Audio**: MP3 and WAV with a known name also pass the `Audio.uop` format checks under the caller's policy.
- **Kind only**, without a parser: XML outside LegacyTerrain, Interface and MainMisc, Lua outside Interface, CSV outside the
  audio tables and GameData, shaders, plain and UTF-16 text, PSD, OLE, plain binary (the `MainMisc` binary, the placeholders).

**Lua** (`syntax_check.rs`) is the client's dialect: 5.1 with `continue` and the bitwise operators `& | ^^ << >>` (the EC
lexer's token table and opcodes; shipped scripts use `continue` and `&`). `full_moon` reads it as Lua 5.3 after a pass that
keeps byte offsets, with `goto`, labels, `//` and `~` refused by token. A backtick is replaced first, because `full_moon` 3.0
panics on one. UTF-16 scripts are read too (2 in EC).

**XML** is read as TinyXML 2.5.3 reads it, then by `roxmltree`. These pass without the client's error flag, so they pass here:

- attributes without whitespace between them (EC `customizehousewindow.xml`, `managedtextures.xml`, `fontscht.xml`);
- a `&` that starts no predefined entity or character reference, and a `<` in an attribute value (KR `icons.xml`);
- a comment that ends at the first `-->` (KR `bulkorderfilter.xml` nests one), and a later XML declaration (KR
  `choicetext.xml`).

An element still open at the end is an error: TinyXML sets error 9 and the Interface loader (`UOXml::LoadInterfaceDocument`)
drops the document. EC and KR `startmenu.xml` lack `</Interface>` and are dropped so; nothing names them, and the real-file
test records them as the known exception ([study](../client_research/ghidra-classic-defs/README.md)).

## Text entries

Every shipped text entry ends its lines in CRLF, and the text editor keeps an entry's encoding, BOM and line endings
(`entry_text.rs`).

- EC: 3,130 UTF-8, 6 UTF-8 with a BOM (Interface), 3 UTF-16 LE with a BOM (2 Interface, 1 MainMisc), and 1 Windows-1252 table,
  `data/gamedata/itemprop.csv`: its `Prized` ends in an `A0` no-break space, so `classify_content` calls it binary while the
  entry editor's kind check counts it as text.
- KR: 626 UTF-8 and 1 UTF-16 LE.
- Some have no final line break: EC Interface 130 of 257, GameData 8 of 78, KR Interface 99 of 486.

## GameData tables

Measured on the 78 EC and 63 KR text entries of `GameData.uop`; the reader is `enhanced/metadata/game_data.rs`.

- **Grammar.** Comma-separated as Excel saves: `"` toggles quoting and is dropped, quoted fields hold commas, there are no
  escapes, every line has an even number of quotes, and fields are not trimmed. The longest line has about 460 characters;
  the client's line buffer holds 2,046.
- **Comments and names.** `#` rows are comments: craft and house tables open with a `#int,int,...,string` type row, and the
  house tables and `skilldata.csv` carry 11 to 13 of them. Blank lines separate records in the clothing tables. Column names
  are the row before the first record (`abilities.csv` has a `,,,,,Buff,...` row above them; it and
  `starting_wearables_human_female.csv` repeat a name).
- **Records** start with an integer id, unique except in some house tables. Field counts match the header except in
  `elfskinhues.csv` (3 or 2), `playerstats.csv` (EC 7, 6 or 5; KR 6 or 5) and `mobart.csv` (3, or 5 with empty or blank
  extras). Values are integers, `TRUE`/`FALSE` or text.
- **Who reads them.** UOSA.exe opens eight itself, with "ID exceeds limit range" messages: `abilities`, `bugreport`,
  `equipconv`, `legacycontainers`, `legacyterrainmap`, `mobart`, `skilldata`, `weaponability`. The Interface Lua reads
  others (`itemprop`, `tipoftheday`). That the C++ tables go through the audio tables' CSV reader is probable, not traced.
- **Still unnamed** (hashes): 7 house customization tables (`06049F5F9520EEC6`, `180B76710FCCF153`, `2103671F4F662B94`,
  `341EC3C28A7BCB26`, `629EA7108E6459EF`, `92C3AA51CEABDC49`, `E010A4D243ABA65F`) and the OLE file `B31F680844B96EB9`.

[`classify_content`]: ../../lib/uocf/src/enhanced/packages/image_census.rs
