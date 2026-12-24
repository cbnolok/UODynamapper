# Classic client file coverage

What uocf reads, modifies and writes in every file type of the Classic client, and which files need no reader because
no client reads them. Every UOP saves back byte for byte and nearly every type the 2024 client reads has a strict
reader and a byte-exact writer; what is missing is under [Still open](#still-open). The Classic counterpart of
[ec_uop_coverage.md](ec_uop_coverage.md).

The table covers the canonical client (`_Ultima Online Classic`, 2024, `client.exe` 7.0.102.3: 22 UOP packages, 98
MUL/IDX files, 13 `.def` files, text, config and localized files) and the older formats of UO Gold, Mondain's Legacy
(ML) and Classic 7.0.20 (the old `tiledata.mul` layouts, the map and statics difs, `verdata.mul`). "fp" is the fully
patched 2026 client. Audited 2026-11-01 from the code and the tests, later rows added with their writers: every "RT"
names the test that asserts it. The error rules of each strict reader are in its module's documentation.

Rerun the audit's evidence:

```sh
C=/mnt/dati/_proj_local/_uo_clients
TMPDIR=/home/claudio/test/uop/<date> UO_CC_CLIENT_DIR="$C/_Ultima Online Classic" \
  UO_CLASSIC_CLIENT_ROOTS="$C/_Ultima Online Classic:$C/Ultima Online Classic_7_0_20_0:$C/Ultima Online Mondain's Legacy:$C/Ultima Online Gold" \
  cargo test --release -p uocf --test real_files -- --ignored \
  uop_package_unchanged_save::every_classic entry_editor_client_packages::every_shipped classic_client_eras \
  classic_animation_frame_encoding gump_client_encoding classic_art_encoding hues_mul_uop_client::classic audio_writers::classic \
  audio_client_files::classic animation_client_entries::animation_sequence multi_collection_client_entries \
  tileart_client_records::tileart tileart_client_records::rewritten string_tables_client_files::classic \
  string_tables_client_files::string_dictionaries
# the dif tests take other variables:
UO_PRE7_CLIENT_DIR="$C/Ultima Online Mondain's Legacy" UO_CLIENT_ROOTS="$C" \
  cargo test --release -p uocf --test real_files -- --ignored classic_dif_usage classic_facet_difs
# the filter lists also check the KR and EC badwords.lst: add their folders to the roots
UO_CLASSIC_CLIENT_ROOTS="$C/_Ultima Online Classic:$C/Ultima Online Gold:$C/_Ultima Online Enhanced:$C/UO - Old KR" \
  cargo test --release -p uocf --test real_files -- --ignored filter_lists
# credits, help index and asset map: every Classic client, and the EC and KR folders for their MainMisc.uop
UO_CLASSIC_CLIENT_ROOTS="$C/_Ultima Online Classic:$C/_Ultima Online Classic fp:$C/Ultima Online Classic_7_0_20_0:$C/Ultima Online Mondain's Legacy:$C/Ultima Online Gold:$C/_Ultima Online Enhanced:$C/_Ultima Online Enhanced fp:$C/UO - Old KR" \
  cargo test --release -p uocf --test real_files -- --ignored classic_credits_help_asset_map
# the world map images: the clients that ship facetNN.mul (the others are skipped)
UO_CLASSIC_CLIENT_ROOTS="$C/_Ultima Online Classic:$C/_Ultima Online Classic fp:$C/Ultima Online Classic_7_0_20_0" \
  cargo test --release -p uocf --test real_files -- --ignored classic_facet_images
# the map tools keep the image in step: patch-classic and convert on one client
UO_CC_CLIENT_DIR="$C/_Ultima Online Classic" cargo test --release -p uocf-cli --test facet_image_cli -- --ignored
```

## Still open

- `Macros.txt` and `Default.mac`: the client reads `macros.txt` with `keynames.txt`; the grammar is not traced
  (skipped by request).
- `VerdataFile` follows the documented layout but was never checked against a shipped file: no client at hand has a
  `verdata.mul`.
- `mobtypes.txt` has a reader in udd-conv only and no writer; `desktop.nwb` has no reader (its grammar is traced).
- Editing the map in dynamapper (option C of the [map writers note](proposals/2026-11-01-classic-map-writers.md)).

## Terms

- **Read**: *typed* = a reader that gives the fields (or pixels, samples); *raw* = bytes only; *no* = nothing in
  the repository reads the file.
- **Modify**: *editor* = a typed edit (fields, images, KDL) that writes the file back; *replace* = whole-entry
  replace or add. Every entry of every Classic UOP has *replace* through `uocf::enhanced::entry_edit::UopEntryEditor`
  (`uocf-cli uop replace-entry` / `add-entry`, "Replace file..." in `uocf-editor-gui`): the census
  `entry_editor_client_packages::every_shipped_entry_passes_its_own_check` (`UO_CC_CLIENT_DIR`) passes on all
  94,654 Classic entries. `artLegacyMUL` entries must decode as a static or hold a land diamond
  (`classic::art::check_art_payload`), `map*LegacyMUL` entries be whole 196-byte blocks, `soundLegacyMUL` entries
  have samples after their header.
- **Write**: *writer* = bytes are produced from the typed form. *RT* = a real-file test asserts that the shipped file
  (or every shipped entry) decodes and re-encodes byte for byte; *RT but padding* = byte for byte except padding
  that the shipped files fill with old memory (the encoder writes zeros); *RT (synthetic)* = only unit tests do; *raw copy* =
  the bytes are moved between containers unparsed; *no* = no writer.
- **Package RT**: an unchanged save of every Classic UOP is byte-identical (`SaveLayout::Preserve`):
  `uop_package_unchanged_save::every_classic_client_package_saves_unchanged_byte_for_byte` (`UO_CLASSIC_CLIENT_ROOTS`),
  22 packages of the canonical client and the 8 of 7.0.20.
- **Stale UOP bytes (Classic fp)**: `map0`, `map1` and `map1xLegacyMUL.uop` of the fp client hold 1,076,787,
  960,540 and 960,540 bytes that no entry or table uses (old memory). Any uocf UOP save writes zeros there, an
  unchanged one too, so those three come back equal to an unchanged save, not to the original file; every entry
  and table is the same. Left as it is (the user, 2026-11-01): the client never reads those bytes.
- **Old map and statics files (Gold, ML)** come back with the same cells and statics but not the same bytes: a write
  replaces their arbitrary block headers and index extras
  ([measured layout](proposals/2026-11-01-classic-map-writers.md#measured-layout)). The editor's Maps view copies
  the source files when nothing changes.
- **MUL/UOP repack**: `uocf-cli mul-convert extract|pack` and the editor's Convert panel share
  `uocf::classic::mul_convert`, which preserves Classic art,
  gump and sound payloads under their entry hashes on the 2024 and 2026 clients
  (`real_classic_packages_extract_and_pack_back_to_their_payloads`, `UO_CC_CLIENT_DIR`). Gump extraction accepts
  seven- and eight-digit paths. Packing uses the canonical eight-digit spelling unless the source package
  in `--uop-template-dir` uses only the seven-digit alias for that slot. The typed multi converter uses six-digit
  paths and the full 16-bit id range, preserves the two part flags in High Seas MUL, and reads loose `housing.bin`
  alongside the MUL pair. Part string ids and empty multis can be recovered from the source UOP template.
  Both Classic MultiCollection packages repacked byte for byte with their templates. Maps use the typed map writer,
  including the trailing block and partial last entry.

## UOP packages

| Package | Entries | Read | Modify | Write | CLI / editor | Modules |
|---|---|---|---|---|---|---|
| `AnimationFrame1-4.uop` | 476 / 4,628 / 4,080 / 426 `animationlegacyframe` | typed (`ClassicUopEntry`) | editor: PNG folder + KDL import, frames replaced per action | writer, RT (`classic_animation_frame_encoding::every_classic_uop_frame_round_trips`); edit RT (`folder_imports_and_writers_change_only_the_edited_entries`) | `classicanim`; Animations view (export, import, replace) | `classic/animation/anim_frames/uop.rs` |
| `AnimationSequence.uop` | 370 | typed (shared with EC) | entries rewritten by the frame import | writer, RT (`animation_client_entries::animation_sequence_reencodes_every_client_entry`) | via `classicanim` / `animframe` | `animation_sequence.rs` |
| `MainMisc.uop` | 4 (2 TinyXML, 1 UTF-16 text, 1 binary) | XML parse check, text decode | replace; text editor | text: RT through `entry_text` | UOP explorer text view | `enhanced/packages/entry_text.rs` |
| `MultiCollection.uop` | 862 multis + `housing.bin` | typed | editor (multis, housing KDL) | writer, RT (`multi_collection_client_entries::every_multi_reencodes_identically`, `housing_bin_reserializes_identically_directly_and_through_kdl`); edit RT (`rewritten_multi_collection_changes_only_*`) | Multis, Housing views | `enhanced/multi*`, `enhanced/housing*` |
| `artLegacyMUL.uop` | 39,386 | typed (land raw 44x44, static RLE) | replace (static or land check); from an image (`replace_image`, land or static by the entry's id) | writer, RT but padding (`classic_art_encoding::every_shipped_art_record_encodes_back`) | `uop replace-image`, `classic-image`; Art view export/import, UOP explorer image replace; `mul-convert` | `classic/graphics/art.rs`, `art_write.rs` |
| `gumpartLegacyMUL.uop` | 4,456 (4,422 gumps, 34 0x0 placeholders) | typed | replace from an image (`replace_image`) | writer, RT (`gump_client_encoding::every_shipped_gump_encodes_back`) | `uop replace-image`, `classic-image`; Gumps view export/import, UOP explorer image replace | `classic/ui/gump.rs`, `gump_write.rs` |
| `map0-5(x)LegacyMUL.uop` | 8-113 blocks each, 11 packages | typed (`MapPlane::init_uop`) | replace (whole-block check) | writer (`classic/maps/map_write.rs`, through `SaveLayout::Preserve` with the shipped package as template), RT on 7.0.20 and 2024 (fp: every entry, but the stale unused bytes any save zeroes) (`classic_map_writers::classic_maps_and_statics_write_back_mul_and_uop`) | `facet convert`, `facet patch-classic`, `mul-convert`; Maps view (whole-facet conversion and save) | `classic/maps/map.rs`, `facet_sources.rs`, `map_edition.rs` |
| `soundLegacyMUL.uop` | 1,655 | typed (`SoundMap`) | editor (replace, add from WAV) | writer, RT (`audio_writers::classic_sounds_and_defs_write_back_and_edit`) | `sound`; Sounds view (replace, save, export) | `classic/audio/sound.rs`, `sound_edit.rs` |
| `string_dictionary.uop` | 1 | typed | editor | writer, RT (`string_tables_client_files::string_dictionaries_write_back_byte_for_byte`) | `strings`; String dictionary view | `enhanced/strings/string_dictionary.rs` |
| `tileart.uop` | 37,756 | typed | editor | writer, RT (`tileart_client_records::tileart_reencodes_every_client_record`); edit RT | Tile metadata view (edit, save) | `enhanced/metadata/tileart.rs` |

## MUL/IDX files

Reader checks over every era: `classic_client_eras::classic_client_files_parse_fully` (`UO_CLASSIC_CLIENT_ROOTS`:
tiledata, maps, statics, multis, hues, radarcol, art, gumps, texmaps, anims, animdata, lights, difs, verdata).

| File | Read | Modify | Write | CLI / editor | Modules |
|---|---|---|---|---|---|
| `anim.mul`-`anim5.mul` + `.idx` (Gold/ML: `anim-anim4`; fp: `anim6`) | typed | editor: frames appended or replaced per action | writer, RT (`classic_animation_frame_encoding::every_classic_mul_frame_round_trips`); edit RT | `classicanim`, `export-anim-patch`; Animations view | `classic/animation/anim_frames/mul.rs`, `anim.rs` |
| `animdata.mul` | typed (every byte kept, trailing bytes too) | API (fields) | writer (`AnimData::to_bytes`), RT on every era (`classic_mul_writers::classic_tile_radar_animdata_and_multimap_files_write_back_byte_for_byte`) | Animated items view (fields edited, saved to a copy) | `classic/animation/animdata.rs` |
| `art.mul` + `artidx.mul` | typed | from an image (`image_files`: the record appended to a copy, its index record pointed there, the extra field kept) | records: RT but padding (`every_shipped_art_record_encodes_back`); file: raw copy from the UOP; import: `classic_image_import` | `classic-image`; Art view export/import; `mul-convert` | `classic/graphics/art.rs`, `art_write.rs` |
| `fonts.mul`, `unifont*.mul` (13) | typed (RGBA glyphs) | glyphs (`AsciiFontsFile`, `UnicodeFontData::set_glyph`) | writer, RT on every era plus an edit read back (`classic_difs_fonts_and_music::classic_fonts_write_back_byte_for_byte`): `fonts.mul` keeps its 143 bytes after the faces; `unifont*.mul` lays the glyphs out in code point order as shipped, keeping the unread bytes after the width-0 glyphs of `unifont3` on and U+FFE0's offset to the file end | Fonts view (glyphs, Unicode pages, sample text; a glyph's pixels, size and fields edited, saved to a copy) | `classic/ui/fonts.rs` |
| `gumpart.mul` + `gumpidx.mul` (older clients) | typed | from an image (`image_files`: the rows appended to a copy, the index extra field the new size) | rows: RT (`every_shipped_gump_encodes_back`); file: raw copy from the UOP; import: `classic_image_import` | `classic-image`; Gumps view export/import; `mul-convert` | `classic/ui/gump.rs`, `gump_write.rs` |
| `hues.mul` | typed | editor (Hues view; `HuesMul::hue_mut`) | writer, RT (`hues_mul_uop_client::classic_hues_mul_round_trips_through_own_uop_in_both_modes`: the file comes back byte for byte through a written `Hues.uop`) | `hues mul-to-uop`/`uop-to-mul`; Hues view (edit, save, convert) | `classic/graphics/hues.rs` |
| `light.mul` + `lightidx.mul` | typed (`LightMap::light`: the signed intensities; RGBA of the lighting pixels; `LightMulFile`: intensities, dimensions, the bytes after the pixels) | API (`set_light`) | writer (`LightMulFile::to_bytes`), RT on every era and an edit read back by `LightMap` (`classic_indexed_mul_writers::classic_multi_light_and_texmap_files_write_back_byte_for_byte_and_edit`) | Tex/Art view | `classic/graphics/light.rs`, `classic/graphics/light_write.rs` |
| `mapN.mul` / `mapNx.mul` (older clients) | typed | API (`ClassicMapBlocks::set_cell`) | writer, RT on 7.0.20 (Gold and ML: rewritten in the modern layout, the block headers being the index) | `facet convert`, `facet patch-classic`; Maps view (radar colours, tile and statics on hover; whole-facet conversion and save) | `classic/maps/map.rs` |
| `multi.mul` + `multi.idx` | typed (old and HS record sizes; `MultiMulFile` keeps the HS field) | API (`set_parts`) | writer (`MultiMulFile::to_bytes`) in the part size read, RT on every era and an edit read back by `MultiMap` (`classic_indexed_mul_writers::classic_multi_light_and_texmap_files_write_back_byte_for_byte_and_edit`) | Multis view (Classic MUL source: parts edited, a multi added, saved to a copy); `mul-convert` | `classic/multis/multi.rs` |
| `radarcol.mul` | typed (`Vec<Rgb555>`) | API | writer (`encode_radarcol`), RT on every era (`classic_mul_writers::classic_tile_radar_animdata_and_multimap_files_write_back_byte_for_byte`) | Tex/Art view; `facet rebuild-radar` | `classic/maps/radarcol.rs` |
| `sound.mul` + `soundidx.mul` (older clients) | typed | editor | writer, RT (`classic_sounds_and_defs_write_back_and_edit`) | `sound`; Sounds view (a slot replaced, renamed or added) | `classic/audio/sound_edit.rs` |
| `staidxN.mul` + `staticsN.mul` (`x` editions too) | typed | API (`ClassicStaticsBlocks::add_static`, after the cell's statics in (y, x) order) | writer in the modern layout, RT on 7.0.20, 2024 and fp (Gold and ML: same records, modern layout) | `facet convert`, `facet patch-classic`; Maps view (read, whole-facet conversion and save) | `classic/maps/statics.rs` |
| `texmaps.mul` + `texidx.mul` | typed (`TexmapMulFile`: RGB555 colors) | API (`set_texture`, `TexmapRecord::from_rgba`) | writer (`TexmapMulFile::to_bytes`), RT on every era and an edit read back by `TexMap` (`classic_indexed_mul_writers::classic_multi_light_and_texmap_files_write_back_byte_for_byte_and_edit`) | Tex/Art view, legacy terrain editor | `classic/graphics/land_texture.rs` |
| `tiledata.mul` (6 layouts: 32/64-bit flags, 16,384/32,768/65,536 statics) | typed, every byte kept (the unknown item bytes and the block headers too) | API (`land_tiles_mut`, `item_tiles_mut`) | writer (`TileData::to_bytes`) in the layout read, RT on every era and an edit changing only its bytes (`classic_mul_writers::classic_tile_radar_animdata_and_multimap_files_write_back_byte_for_byte`) | Tile Metadata view (every field edited, saved to a copy) | `classic/tiledata.rs` |
| `mapdifN`/`mapdiflN`, `stadifN`/`stadifiN`/`stadiflN` (Gold, ML; the 2024 client still ships `stadif0-2`) | typed, applied on request; baked into the base map (`bake_map_difs`, `bake_static_difs`: every id, a later one winning), equal to the dif-applying readers on Gold and ML (`classic_map_writers::baked_difs_match_the_dif_applying_readers`) | records (`MapDifFile`, `StaticDifFile`: a block id's last listing set, its listings removed) | writer (`classic/maps/dif_files.rs`: the ids as listed, duplicates and order too; the unused `stadifi` extras kept), RT on every client that ships them (Gold and ML maps and statics 0-2, 2024 and fp statics 0-2) plus an edit read back (`classic_difs_fonts_and_music::classic_map_and_static_difs_write_back_byte_for_byte`); also baked | `facet from-classic --include-map-difs/--include-static-difs`, `facet convert --difs` | `classic/maps/map_statics_diff.rs`, `facet_sources.rs`, `dif_files.rs`; `classic_facet_difs`, `classic_dif_usage` |
| `verdata.mul` (Gold, ML) | typed, patches applied on request | patches (`VerdataFile::set_patch`, `remove_patch`) | writer (`VerdataFile::to_bytes`: count, records, payloads in record order), **unverified against a shipped file**: no client at hand ships one, so it is tested on synthetic files only (`verdata::tests::the_writer_lays_out_the_documented_layout_and_reads_back`, read back by `Verdata`). The `.vd` anim patch writer is another format | editor "include verdata" | `classic/formats/verdata.rs` |
| `facet00-05.mul` (7.0.20, 2024, fp; not in Gold or ML, whose map gump shades `multimap.rle`) | typed (`FacetImageFile`: rows of runs kept as read; strict as the 2024 client draws them in the map item gump, plus a size check the client does not make; a colour with bit 15 set is drawn black) | pixels (`set_pixels`: a changed row encoded greedily, the others kept); RGBA image export and import | writer, RT on 7.0.20, 2024 and fp, through a PNG too, plus an edit read back (`classic_facet_images::facet_images_write_back_byte_for_byte_and_through_png`); rendered from a map by the slope rule, an approximation (94.4% of Tokuno's pixels exact on 2024, `classic_facet_images::the_slope_rule_renders_close_to_the_shipped_image_and_a_resized_map_gets_its_size`) | `facet patch-classic` re-renders the edited tile and its slope neighbours; `facet convert --target-client` (7.0.x) with [`--facet-image`](proposals/2026-11-01-classic-map-writers.md#world-map-images) (`facet_image_cli`); editor view open | `classic/maps/facet_image.rs`, `facet_image_render.rs`; `ghidra-classic-map-image` |
| `speech.mul` | typed, strict (UTF-8, whole records) | records | writer, RT on every era (`classic_speech_and_skills::classic_speech_skills_and_skill_groups_write_back_byte_for_byte`) | Def files view (edit, save) | `classic/tables/speech.rs` |
| `skills.mul` + `Skills.idx`, `skillgrp.mul` | typed, strict (action flag, NUL-terminated Latin-1 names; groups in range); the Unicode `skillgrp.mul` of ClassicUO too | skills and groups | writer, RT on every era plus a renamed skill and group (same test) | Def files view (edit, save) | `classic/tables/skills.rs`, `indexed_mul.rs` |
| `palette.mul`, `animinfo.mul`, `sjis2uni.mul` | typed, strict as the 2024 client reads them (`ghidra-classic-text-tables`: 256 RGB colours; two-byte entries, 2000 read, a zero byte an error as the client calls it corrupted; 65,536 UTF-16 units) | colours, entries, code units | writer, RT on every era (`classic_text_tables::classic_palette_animinfo_and_sjis_write_back_byte_for_byte`) | no | `classic/formats/small_binaries.rs` |

## Text, def and config files

| File | Read | Modify | Write | CLI / editor | Modules |
|---|---|---|---|---|---|
| `Cliloc.*` (8 languages) | typed | editor | writer, RT (`string_tables_client_files::classic_cliloc_files_write_back_through_the_table_format`) | `strings`; Clilocs view (edit, save) | `classic/tables/cliloc.rs`, `enhanced/strings/localized_strings.rs` |
| `Sound.def`, `Music.def` | typed, strict | editor (table) | writer, RT (`classic_sounds_and_defs_write_back_and_edit`) | `sound`, `audio`; Def files view (edit, save) | `classic/audio/audio_def.rs` |
| `Music/Digital/Config.txt` + MP3s | typed, strict | entries (`MusicConfig::set`, `remove`) | writer (`MusicConfig::to_text`: every line as read, comments, spacing and CRLF too), RT on every era plus an edit changing only its line (`classic_difs_fonts_and_music::classic_music_config_writes_back_byte_for_byte`) | `audio`; Audio view (edit, saved to a copy) | `classic/audio/music.rs` |
| `Body.def`, `Bodyconv.def` | typed; strict as the client reads them (`def_files.rs`) | records (add, edit, remove) | writer, RT on every era plus an edit read back by `BodyDef`/`BodyConvDef` (`classic_def_files::classic_def_files_read_strictly_and_write_back_byte_for_byte`) | via the mobile packer (udd-conv); Def files view (edit, save) | `classic/animation/body_def.rs`, `bodyconv_def.rs`, `def_files.rs` |
| `Anim1-4.def`, `Corpse.def`, `Equipconv.def`, `art.def`, `gump.def`, `TexTerr.def` | typed, strict as the client reads them (`ghidra-classic-defs`), line and column errors | records | writer, RT on every era (same test) | Def files view (which line the client uses; edit, save) | `classic/tables/def_files.rs` |
| `Login.cfg`, `Uo.cfg` | typed, keeps comments, unknown lines and endings | editor (login servers) | writer; folder census `client_login_servers::every_client_folder_tells_where_its_login_server_comes_from`, edits synthetic | `login`; patcher | `client/login_servers.rs` |
| `mobtypes.txt` | typed (udd-conv only) | no | no | mobile packer | `udd-conv/src/animation/mobile_anim_cc.rs` |
| `Multimap.rle` | typed | editor (bitmap or PNG import) | writer, RT on every era (`classic_mul_writers::classic_tile_radar_animdata_and_multimap_files_write_back_byte_for_byte`) | `multimap`; Multimap view (edit, save, export) | `classic/maps/multimap_rle.rs` |
| `stitchin.def` | **no**: read only by the discontinued 3D client, `uotd.exe` (Gold and ML; the 2024 `uotd.exe` is a stub saying the 3D client is no longer supported). Its rules, for the renderer, are [below](#stitchindef-what-the-rules-mean) | | | | |
| `Intrface.def` | **no**: read only by the discontinued 3D client, `uotd.exe` | | | | |
| `entitled.def` | **no**: a cache the client writes. The 2024 client stores the server's feature flags (big-endian in the packet, probably 0xB9) there as 4 little-endian bytes whenever they arrive and reads them back at start-up, 0 when missing (`ghidra-classic-ui-files`: `Entitlement_OnFeaturesPacket`, `Entitlement_LoadCache`); named by ML, 7.0.20, 2024 and fp | | | | |
| `Intloc*`, `Chat.*`, `Gesture.*`, `Gt_*`, `Intro.*`, `Tilehelp.*`, `Tooltips.*`, `Professn.*`, `options.*`, `OPTNUOTD.*`, `SKILL16/30.*`, `Skilname.*`; `Langcode.iff` | typed, strict (`LocalizedTextFile`: IFF `INFO`, `TEXT` as Latin-1 or UTF-16LE by the `INFO` width, `TIME`, `POSN`/`COLR`, `Tilehelp`'s `TKEY` tile groups; `LanguageCodesFile`: 135 codes) | strings and rows | writer, RT on every era: all 652 tables and `Langcode.iff` of Gold, ML, 7.0.20, 2024 and fp, plus an edited string read back (`classic_ui_files::classic_localized_text_and_language_codes_write_back_byte_for_byte`) | no | `classic/formats/iff.rs`, `localized_text.rs` |
| `doors/floors/misc/roof/stairs/walls/teleprts.txt`, `suppinfo.txt` | typed, strict as the 2024 client reads them (`ghidra-classic-text-tables`: two header lines, then `%d` rows kept with the client's minimum count, the comment after them kept; `suppinfo`: a word under 32 bytes, the tile and 14 flags) | rows | writer (`DefDocument`: every line as read), RT on every era plus an edit changing only its line (`classic_text_tables::classic_house_tables_and_suppinfo_write_back_byte_for_byte`) | no | `classic/tables/house_tables.rs` |
| `Prof.txt` | typed, strict as the 2024 client reads it (`Begin`/`End` blocks, `strtok` keywords, `TrueName` up to the next quote, `atol` values); the shipped `Spirit Speak` and `Evaluate Intelligence` are kept as the client reads them, skill -1 with the value 0 | lines (`ProfessionLine`), professions (`ProfessionsFile::professions`) | writer, RT on every era plus an edit changing only its line (`classic_text_tables::classic_professions_write_back_byte_for_byte`) | no | `classic/tables/professions.rs` |
| `Keynames.txt` | typed, strict (89 names, scan codes 0-88) | names (`KeyNamesFile::set_name`) | writer, RT on every era plus an edit (`classic_text_tables::classic_key_names_write_back_byte_for_byte`) | no | `classic/tables/key_names.rs` |
| `Tile256/1024.txt`, `Arttable.cfg` | typed; **not read by the client** (no 2024 or UO Gold client holds the names), so what ships is accepted and only what the model cannot hold is an error (`Tile*`: a tile and a number per line; `Arttable.cfg`: the `art.def` grammar) | records | writer, RT on every era plus an edit (`classic_text_tables::classic_unread_tables_write_back_byte_for_byte`) | no | `classic/tables/legacy_tables.rs` |
| `gamegen.txt` | **no**: not read by the client (no client holds the name); 11 bytes, `metrics.txt` | | | | |
| `Uobscene.lst`, `Obscene.lst`; `badwords.lst` (KR, EC) | typed, strict (`FilterList`): `Uobscene.lst` UTF-16LE with every unit shifted up by 13 (named `uobscene.lst` in `client.exe` of every era), read as the 2024 client reads it and writes it itself (`ghidra-classic-ui-files`: `Uobscene_ReadWord`, `ChatFilterLists_Load`/`_Save`), at most 29 units a word and 120 words; `Obscene.lst` printable ASCII rotated by 13 within space..tilde (named by no client); `badwords.lst` plain UTF-16LE (`UOSA.exe`, `UOKR.exe`; Lua `WindowData.BadWordList`). The schemes were found from the data: the KR `badwords.lst` is `Uobscene.lst` unshifted, every `Obscene.lst` word is one of its words; the EC list differs from the KR one in one line. The readers of the last two were not traced | words (`set`, `push`, `remove`) | writer, RT on Gold, ML, 7.0.20, 2024, fp, EC, EC fp and KR, plus an added word read back and its removal restoring the file (`filter_lists::filter_lists_write_back_byte_for_byte`); a client-written list (synthetic) too (`filter_lists::tests::a_client_written_uobscene_list_reads_and_writes_back_byte_for_byte`) | no | `classic/tables/filter_lists.rs` |
| `ignore.lst`, `conf_ignore.lst` (2D); `friends.lst`, `ignore.lst`, `channel_ignore.lst` (KR, EC) | **no**: lists the clients keep themselves (the 2024 client writes and reads back 30-byte name and `u32` serial records, `ChatFilterLists_Save`/`_Load`; the KR and EC names come from their executables, and no client ships those); ML ships an empty `ignore.lst` | | | | |
| `metrics.txt`, `Macros.txt`, `Default.mac` | **no** (`metrics.txt` is written by the client, a hardware report; `macros.txt` is read with `keynames.txt`, its grammar not traced) | | | | |
| `Credits.dat` | typed, strict as the 2024 client reads it (`ghidra-classic-ui-files`: `Credits_Load`, `Credits_ParseColour`): a line whose first token is `!` holds `color`, `defaultcolor`, `font`, `defaultfont` and `song` directives (the Gold client has the same keywords), every other line is text, kept as bytes | lines (`CreditsFile::set_line`, `insert_line`, `remove_line`; `CreditsLine::directive_line`) | writer, RT on Gold, ML, 7.0.20, 2024 and fp plus an added directive line read back and its removal restoring the file (`classic_credits_help_asset_map::credits_write_back_byte_for_byte`) | no | `classic/ui/credits.rs`, `text_mode_lines.rs` |
| `Helpindx.dat` | typed, strict as the 2024 client reads it (`HelpIndex_Load`): `#` comments, rows of an optional `@` (the topic's flag 0), the topic id, three cliloc numbers and linked topic ids, tab-separated | lines (`HelpIndexFile::set_line`, `insert_line`, `remove_line`; `HelpTopic`) | writer, RT on Gold, ML, 7.0.20, 2024 and fp (the same file everywhere) plus an edited row read back and restored (`classic_credits_help_asset_map::help_index_writes_back_byte_for_byte`) | no | `classic/ui/help_index.rs` |
| `Data/assetmap.xml` (and the `data/assetmap.xml` entry of `MainMisc.uop`) | typed, strict as the 2024 client reads it (`AssetMap_Load` and the three handlers: TinyXML, `<assetmap>` holding `simplemap`, `patternmap` and `bitmaskmap` with `section` children). **The 2024 client reads the `MainMisc.uop` copy**: it opens `Data/assetmap.xml` through `VirtualFile_Open` in its UOP-only mode, so the loose copy the 2024 and fp clients also ship (with `../../Runtime/` paths, no type 26) is not read | attributes and mappings (`AssetMap::set_attribute`, `remove_attribute`, `push_mapping`, `remove_mapping`; every edit must read back) | writer, RT on the `MainMisc.uop` entry of 2024, fp, 7.0.20, EC, EC fp and KR and on the loose 2024 and fp copies, plus an edit read back (`classic_credits_help_asset_map::asset_maps_write_back_byte_for_byte`) | no | `classic/tables/asset_map.rs` |
| `desktop.nwb` | **no**: the client's saved-desktop format, shipped as the default desktop. The 2024 client (`Desktop_LoadForCharacter`, `Desktop_Load`) reads it when no `Desktop/<account>/<shard>/<character>/desktop.uos` (or `Desktop/common/desktop.uos`) exists, and saves desktops only as `desktop.uos` and `desktop.uo1`-`uo6` (`Desktop_Save`). Grammar: a `u32` serial (replaced by the player's), then records of a `u8` kind and a fixed payload per kind until the end, 31 kinds (0-30; 18 and 31 up stop the read; the sizes are in `ghidra-classic-ui-files`); the shipped file (7.0.20, 2024, fp, identical) is 12 records | | | | |
| `Anim256/1024.bin`, `Antx256/1024.bin`, `Blueprints.tbp`, `Models/*.lst` (Gold, ML) | **no**: read only by the discontinued 3D client, `uotd.exe` | | | | |
| `Version.*` | **no**: `version.dat` is named by the 7.0.20 and 2024 clients, which open and close it without reading it (probable, `ghidra-classic-text-tables`); `Version.txt` is named by no client or patcher | | | | |
| `*.myp` | **no**: the patchers' manifests (`UO.exe`, the EC `uopatch.exe`: `mft`, `patch.myp`), not read by any client | | | | |
| `UO.bin` | **no**: a copy of `UO.exe` (the launcher and patcher), byte for byte | | | | |

The executables are read for facet sizes and login sites (`client`, `uocf-cli exe`), not listed here.

### `stitchin.def`: what the rules mean

The 2D, KR and EC clients don't apply these rules: only `uotd.exe` names the file. They describe how the 3D
client stitched worn models together, and are kept here for a renderer that wants the same covering rules. The
file starts `ver 1`, `//` starts a comment, and a block runs from `# <model id>` to `# enddef` (also
`#enddef`). The file has a male section, then a female one, whose ids are mostly the male id plus 1000. The
meanings below are read from the shipped file and its comments (probable; the uotd reader was not traced).
Inside a block:

- `covers <regions>`: the body regions the model hides; `coveredBy <regions>`: the regions where another worn
  model that covers them hides this one (`HEAD`,
  `FACE`, `EARS`, `NECK`, `TORSO`, `UPPER_ARMS_TOP`/`BOTTOM`, `LOWER_ARMS_TOP`/`BOTTOM`, `HANDS`, `PELVIS`,
  `UPPER_LEGS_TOP`/`BOTTOM`, `LOWER_LEGS_TOP`/`BOTTOM`, `FEET`);
- `remove <ids>`: other worn models not drawn while this one is worn (a helm hides some hair styles; a robe
  hides helms, hair and long skirts);
- `replace A with B`: a worn model A drawn as B while this one is worn (under a robe, pants become their
  lower-section model; under a helm, hair becomes "hat hair");
- `whenhuedreplacewith B`: the greyscale model drawn when the item is hued.

The 2024 file has 1,314 blocks, with 660 `coveredBy`, 498 `covers`, 472 `remove`, 3,547 `replace` and 24
`whenhuedreplacewith` lines. Some block ids repeat (485, 682), and one stray id list sits outside any block (line
8744). Gold, ML and 7.0.20 each ship a different file; 2024 and fp ship the 7.0.20 one.

## Classic art encoding

`classic/graphics/art_write.rs`, measured on every record of the Classic (`artLegacyMUL.uop`), Classic fp, 7.0.20,
Mondain's Legacy and UO Gold (`art.mul`) clients (`classic_art_encoding::every_shipped_art_record_encodes_back`):

- The art id decides: below 0x4000 a land tile, else a static (item id + 0x4000). Confirmed in the 7.0.102.3
  client: `UOClassicArt::GetArtRecord` 0x005d7c00 (`docs/client_research/ghidra-classic-art/`).
- Land: 2,048 bytes, the 1,012 diamond colors then 24 bytes, zero in the Classic clients, old memory in 3,725
  Mondain's Legacy and UO Gold records. Color 0 is opaque black.
- Static: `u32` byte length of the rows (not read by the client), `u16` width, height, a `u16` offset per row,
  the rows: `(x offset, run)` pairs and their colors, `(0, 0)` at the end, each row padded to 4 bytes with one
  `u16`. A row equal to an earlier one points at it. No run holds color 0 or touches the next run; no color
  sets bit 15.
- The padding words: of 973,367 in the Classic client, 12% are zero, 71% equal the word at the same offset of
  the previous record (by id) and 12% another word of the record: an uncleared buffer reused from record to
  record (probable). So about 1 static in 10 is byte for byte; all are byte for byte outside the padding.

| Client | Land records (byte for byte) | Static records (byte for byte; not decodable) |
|---|---|---|
| Classic | 2,859 (100%) | 36,527 (3,517) |
| Classic fp | 4,244 (100%) | 39,189 (3,694) |
| 7.0.20 | 2,855 (100%) | 31,648 (3,118) |
| Mondain's Legacy | 2,288 (292) | 19,460 (2,164; 1) |
| UO Gold | 1,784 (55) | 17,824 (1,635; 1) |

Every record but the two that do not decode (one each in Mondain's Legacy and UO Gold) gives back its colors
and is byte for byte outside the padding. From an image: the gump rules (alpha 0 or 255, 5-bit rounding, opaque
black stored as 0x0001 in a static); a land tile is a 44x44 image with an opaque diamond and transparent corners.
