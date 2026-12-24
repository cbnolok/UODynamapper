# Client audio: formats, names and tables

What the shipped clients' audio files hold, how the clients name and pick them, and which files our writers accept. All
of it is readable and writable today with `uocf-cli audio` and `uocf-cli sound`; Dynamapper itself plays no audio.

Measured with `uocf-cli audio census` (2026-10-31) on the 2024 Enhanced Client, the 2024 Classic Client, the old
Kingdom Reborn client and UO Gold. Readers and writers: `lib/uocf/src/audio/` (probe, decode, validate, convert,
census), `lib/uocf/src/enhanced/sound/` (`Audio.uop`, KR's tables), `lib/uocf/src/classic/audio/` (sound slots, def
files, `Config.txt`); their module documentation has each grammar in full. How the clients read and play all this was
traced in Ghidra: `docs/client_research/ghidra-audio/results/`, `uosa_audio.md` (Enhanced Client), `miles_audio.md`
(its decoder, Miles 7.2c), `uokr_audio.md` (Kingdom Reborn), `classic_audio.md` (Classic Client and UO Gold). How Miles
sounds, for a playback path: [miles_playback_reference.md](miles_playback_reference.md).

Rerun:

```sh
C=/mnt/dati/_proj_local/_uo_clients
uocf-cli audio census --client "$C/_Ultima Online Enhanced" --client "$C/_Ultima Online Classic" \
  --client "$C/UO - Old KR" --client "$C/Ultima Online Gold" \
  --dictionary lib/uocf/assets/Dictionary.dic --output census.md --tsv census.tsv
```

## Enhanced Client `Audio.uop` (3,435 entries, 334 MB)

| content | entries | compression | notes |
|---|---|---|---|
| MP3 | 1,764 | none | all CBR, Layer III; 16/22.05/32/44.1 kHz |
| WAV | 1,666 | zlib 1,477, none 189 | all 16-bit PCM |
| text | 5 | zlib | the two tables, three file lists |

- MP3: ID3v2.3 178, v2.4 2, v2.2 1; ID3v1 278; Xing `Info` header 1,438 (none 326). 110 start with zero bytes before
  the first frame. No resyncs, no cut frames, no trailing bytes. 11,150 s in all.
- WAV: 22,048 Hz mono 1,237 (sic: not 22,050), 22,050 Hz mono 424, 44,100 Hz stereo 3, 22,050 Hz stereo 1,
  44,100 Hz mono 1. `fmt ` size 18 in 1,448, 16 in 218. Chunk layouts besides `fmt data`: `LIST DISP bext cart`,
  leading `bext`, `fact`, `CDif`, `_PMX`, `iXML`, `cue`, `LGWV`, `JUNK`. 110 files have odd-sized chunks without
  the RIFF pad byte (the reader accepts both). RIFF sizes always match. 3,174 s in all.
- The 110 unpadded files do not trip Miles' chunk walk (which steps `size + (size & 1) + 8` and so needs the pad
  byte): all 110 lay out `fmt  data LIST DISP bext cart`, and the odd, unpadded chunk is `bext`, after `fmt ` and
  `data`. The walk finds both before it reaches `bext`, so it never mis-steps (checked by simulating the walk on
  every WAV, 2026-11-01). It would not matter anyway: the Enhanced Client never plays these WAVs.
- The WAVs are the legacy sounds: for every one of the 1,655 slots of the Classic `soundLegacyMUL.uop`, the WAV's
  `data` chunk is byte-identical to the slot's PCM. 22,048 Hz is the rate the Classic client plays them at.
- **The Enhanced Client plays only the MP3s.** It plays a sound id from `data/audio/` + the `audio_sounds.csv`
  `FilePath`, and music the same way from `audio_music.csv`; UOSA.exe has no `legacysound` string, and no setting
  selects the WAVs (`uosa_audio.md` Q1). The `legacysounds/` WAVs are dead data for it.
- Entry names are lowercase, `/`-separated; see the tables below. With the current `Dictionary.dic`, 6 entries stay
  unnamed ([below](#unnamed-entries-6)).

### Tables

- `data/audio/audio_sounds.csv`: header `#ID,FilePath`, 1,668 rows, e.g. `0,Sounds\aaaenvir\d_frst01.mp3`. The
  id is the server's sound id (packet 0x54's u16, 0xFFFF skipped), with no offset.
- `data/audio/audio_music.csv`: header `#ID,FilePath,Loop`, 107 rows, loop `0`/`1`.
- Entry name = `data/audio/` + the path with `\` turned into `/` and lowercased (`UOP::NormalizePath`), nothing
  trimmed and `//` not collapsed, built by `sprintf("%s/%s", "data/audio", FilePath)` in 255 bytes (so at most 254).
  The client's CSV reader splits at commas, drops a `"` and toggles quoting, trims nothing, and holds 0x7fe
  characters a line.
- Legacy WAV of sound id N = `data/audio/legacysounds/` + the path without its `sounds/` folder, `.wav` for
  `.mp3`. Sound ids are the Classic slot ids.
- Ids that have an entry: sounds 1,650 MP3, legacy WAV 1,656, music 107.
- Rows naming no entry (`AudioPackage::silent_rows`; warnings in `audio census` and `audio list`): 19 `wave02_l`
  (only its legacy WAV exists), 856 `flame04 .mp3` (a space in the path), 1469 `forcearro`, 1471 `lightningarro`,
  1628..1633 `pirates_*`, 1636..1640 (the `pirates_` prefix missing), 1658..1660 `drz1`..`drz3`. The client plays
  nothing for them: a row without an entry is silent (in mode 0 the failed load is cached for the session), and so
  is an id without a row. Fixing one is a table edit or an entry renamed to the row's path.

### Unnamed entries (6)

- Text, file lists: `2C34B9194A0A0560` (weapon sounds), `668DFEC4FE8F74A1` (ends with `z_end`),
  `AB055D6281ECFEB1` (trap sounds). The same three hashes exist in Kingdom Reborn. MythAudio's table reader
  (`AudioConfig_Init`) has no caller in UOSA.exe, so nothing reads them.
- MP3: `814E39778A04107C`, `8E7736F30EEE5E3B`. Dictionary attacks (0.8 M names from the tables' parts, 4.7 M from
  merged dictionaries) found nothing; no row names them, so the client never plays them.
- WAV: `DBDCE27B2628F5B6`.
- Unverified hints: the retired EC Super Viewer labelled `8E7736F30EEE5E3B` `sounds/highseas/guardian01.mp3`,
  `814E39778A04107C` `sounds/treasure/m_mob_mine.mp3` and `DBDCE27B2628F5B6` `legacy/(1664) guardian01.wav`. Labels
  for display, not hash preimages; they stay out of `Dictionary.dic`.

Five `sounds/highseas/pirates_*_01.mp3` entries have names (the Ghidra pass) but no row either: the rows say
`pirates_*` without `_01`.

## Kingdom Reborn `Audio.uop` (1,553 entries)

MP3 1,544 (all zlib; CBR 1,531, VBR 13; 13 with the last frame cut), text 9 (zlib). 3 unnamed (the file lists).

Kingdom Reborn plays with its own Miles build: its `mss32.dll` is version 7.0x (SHA-256 `272f65a0...`), the Enhanced
Client's 7.2c (`b588b479...`), and the `miles/mssmp3.asi` files differ too (`f6bbeccf...` against `0fb784a9...`). The
validator follows 7.2c. Its frame seek and its handling of a cut last frame are the same in 7.0x, and all 1,544 MP3s
pass it without `--allow-unverified-format`, the 13 cut ones with a note. The rest of the tag skip and frame walk was
not compared with 7.0x; the WAV walk was not read there, and Kingdom Reborn ships no WAV.

### Tables (`lib/uocf/src/enhanced/sound/kr_audio.rs`)

Read the way UOKR.exe reads them (`uokr_audio.md`), with the same CSV reader as the Enhanced Client; the row grammar is
in `kr_audio.rs`. What the shipped tables hold:

- `data/audio/audio_sounds.csv` (`MythAudio::ParseSoundsCsv`), 1,587 lines, CRLF: 17 `;` comments, sections marked
  `!`, and 1,561 sound entries of 14 fields after the marker (type id, name and file name of at most 0x50
  characters, rate, volume, pan, offset, min and max range, repeat (ignored), mono, polygroup, priority, streamed).
  Shipped: rate `1.0-1.1` (1,489) or `1.0-1.0` (72), every other range `*`, mono `1` (1,488) or `*`. The client reads
  a value `-5` as 5 (refused here) and skips a second structure of a name; 11 are shipped (`citynightedit`,
  `walking`, `turfin`, the six `*.mp3` names, ...). At most 4,000 names, 30 structures per file.
- `data/audio/audio_effects.csv` (`UOAudio::LoadEffectsTable`): 1,567 `,ID#,name[,,notes]` rows. `ID#` = the server's
  sound id + 1 ("Mythic code assumes ID 0 to be invalid"); the Enhanced Client has no such offset. 6 ids are defined
  twice (2061..2066; the reader takes the first, the client's choice is not traced) and 11 ids name no sound structure
  (`l_turfin`, music names without `.mp3`).
- A server sound id S plays: the effects row `ID#` S + 1, its structure, that structure's file, `data/audio/` +
  the normalized file name (`KrAudioTables::sound_for_server_id`, `AudioPackage::entry_for`). 1,541 of the 1,567
  rows reach an entry.
- `audio_music.csv` (`,ID#,name,mp3,loop,...`, ids from 10000) and the group, queue and loop tables are kept
  unread.

## Classic sounds

- Slot = 40-byte header (32-byte NUL-padded name, then 8 bytes) + mono 16-bit PCM, which the client plays at
  22,048 Hz (its DirectSound buffers are created at 0x5620 Hz; `classic_audio.md`). The PCM was made at 22,050 Hz.
- Header bytes 32..40: current client `30|40|50|00|76 00 00 00 98 fb 18 00`; UO Gold `cc cc cc cc cc cc cc cc`
  (684), `49 10 40 00 40 94 40 00` (589), `91 10 40 00 28 7a 41 00` (65). They look like uninitialized memory
  (stack/heap fill, pointers) of the packing tool; kept as read. No client reads bytes 0..40 (`Voice_SetData`
  copies from byte 40 on).
- A slot of 40 bytes or fewer counts as missing. `PlaySound` plays no id above 1667 (0x683).
- Current client: `soundLegacyMUL.uop`, 1,655 slots, uncompressed, entry `build/soundlegacymul/NNNNNNNN.dat`
  (8 digits), 3,815 s. No `sound.mul`. UO Gold: `sound.mul`/`soundidx.mul`, 4,096 index entries, 1,338 slots.
- `SoundMap` prefers the MUL pair when both exist; `read_id` takes the id's own slot, and `Sound.def` only when the
  slot is missing.

## `Sound.def` and `Music.def`

Grammar and the client's reading in `lib/uocf/src/classic/audio/audio_def.rs` (`classic_audio.md` Q4, the same in UO
Gold and 7.0.102.3). One `id {targets} extra` per line; 685 ids in UO Gold, 787 in the current client; every group
has one target and every `extra` is 0.

- The client reads ids and targets with `%hd` and skips a `-` (so `{-1}` reads as target 1); the third field is
  required; the first line of an id wins.
- A line applies only when its id has no slot (or one of 40 bytes or fewer). With several targets the client picks
  one at random (`rand() % count`) on every play.
- Both releases ship line 152 `805 {331 0`: the client drops it (`0` follows `331` without a comma), flagged
  `client_ignored`. Ids 778..1440 (UO Gold 778..1338, 351 / 249 ids) write `{-1}`; the parser keeps `-1` and
  notes that the client reads it as 1. Only one line ever applies: `856 {550} 0`, whose slot is missing; every other
  id has a slot of its own (`SoundMap::translation_notes`, in the census).
- `Music.def` is the single line `0 {0} 0`, and no client reads it: neither UO Gold nor 7.0.102.3 has the string.

## `Music/Digital/Config.txt` and the music files

Grammar and the client's reading in `lib/uocf/src/classic/audio/music.rs` (`classic_audio.md` Q5): an id, a file name and
an optional flag; the music loops when the flag is exactly `loop` or `lop` (case-sensitive), and any extension but
`mp3` plays nothing. Current client 103 ids (46 names with `.mp3`, 41 looping), UO Gold 52 (no extensions, 35
looping: line 10 `9 britainpos,lop` loops too). Every file named exists. Music folders: current Classic 91 MP3 + 1
Bink video; UO Gold 40 MP3 + 3 Bink videos. All MP3s CBR.

## MIDI music

No client folder we hold ships a `.mid`, `.midi`, `.rmi` or `.xmi` file, and neither does the OSI patch archive
listing, so the old music is known only from client strings: UO Gold's `client.exe` names `moonglow.mid`, `cove.mid`
and others with the path format `music\\%s%s`, and uses `mciSendCommandA` and `midiOutSetVolume`; the current
`client.exe` still has 49 such names. `lib/uocf/src/audio/midi.rs` reports what a standard MIDI file declares, tested
on synthetic data only. The workspace has no MIDI synthesizer, so the editor's Audio tab shows that report and
exports the file without playing it.

## Writing

An unchanged copy of every shipped sound package, MUL pair, def file and table is byte-identical to the original
(`lib/uocf/tests/real_files/audio_writers.rs`), and after a replace or add every other entry or slot keeps its bytes.

### `Audio.uop` entries (`AudioPackageEditor`, `uocf-cli audio replace|add`, editor "Replace...")

- Checked against what the Enhanced Client's decoder plays (`audio::validate::enhanced_format_report`). The client
  checks nothing itself: `SampleSound_Start` hands the whole entry and its name to Miles 7.2c's
  `AIL_set_named_sample_file`. Every shipped MP3 and WAV passes (3,430 entries, `FormatPolicy::VerifiedOnly`).
  Refused under every policy, with the evidence in `miles_audio.md` and, for the tag skip and the walks,
  `miles_playback_reference.md` ("What the tag skip and the walks accept"):

  | Rule | Evidence |
  |---|---|
  | The content matches the name's extension (`kind_mismatch`) | `SetNamedSampleFile_Impl` picks the decoder by extension; a leading valid ID3v2 (`ID3`, version bytes < 0xFF, syncsafe size) forces MP3 |
  | WAV: `RIFF` with `WAVE` at +8 | `WavInfo_Impl` ("Not a WAV file.") |
  | WAV: Miles' walk (`validate::miles_wav_walk`) takes the `fmt ` and `data` chunks ours finds: from +12, step `size + (size & 1) + 8` in 32 bits, each step landing below the RIFF size (an odd chunk before them needs its pad byte; `data` must start below the RIFF size) | `WavInfo_Impl`; ids compared case-insensitively (`StrnicmpN`); `fmt ` searched first, `data` again from the first chunk; it does not know the file's length, so a walk that leaves the file or a size that steps back is refused |
  | WAV, IMA ADPCM: the search for `fact` ends inside the file; block align not 0 | it runs over the whole RIFF size; without `fact` Miles divides by the block align |
  | WAV: `fmt ` of 16 bytes or more | Miles reads the first 16 (16 and 18 both ship) |
  | WAV: PCM of 8 or 16 bits, IMA ADPCM (tag 0x11, 4 bits), or EXTENSIBLE with `cbSize` ≥ 22, `KSDATAFORMAT_SUBTYPE_PCM` and block align = channels × 2 | `SetSampleFile_Impl`, `InitSampleFromWavInfo` ("Unsupported wave file format.", "Not a WAVEFORMATPCMEX file.", "Not KSDATAFORMAT_SUBTYPE_PCM.") |
  | WAV: mono or stereo, rate not 0 | more channels take the multichannel path, which was not read; any rate plays (`AIL_set_sample_playback_rate`, the mixer resamples) |
  | WAV: a `data` chunk with samples, inside the file | "Invalid or missing data block."; Miles clamps the size neither to the file nor to the RIFF size |
  | MP3: Layer III | `MilesMp3::SeekFrameHeader` rejects layers I, II and reserved, bitrate index 15 and rate index 3 |
  | MP3: the first header Miles' byte scan locks onto is the stream's first frame (`validate::miles_mp3_seek` simulates it) | `SeekFrameHeader` reads a byte while it is at most 0x2000 bytes past the window start, so a header must start within 0x1FFD bytes; the window starts where Miles' skip of a leading ID3v2 tag ends (`Id3v2Tag::miles_leading_skip`: flags not read, footer not skipped, 128 bytes short when the sum carries and the next size byte is odd) and restarts after each inline `TAG` (128 bytes) or valid `ID3` tag (with its footer) it skips; it takes the first sync (`0xFF`, three set bits) that is Layer III with bitrate index ≠ 15 and rate index ≠ 3, and checks no next frame, so a false sync in junk before the stream would be decoded (the 110 shipped files with 720 or 1,044 leading zeros pass) |
  | MP3: Miles' walk over the whole file (`validate::miles_mp3_frames`) decodes the frames of the stream and no others | a sync in junk, or in what is left of a tag, is decoded as a frame; more than 8 KiB without a frame ends the stream, and a header of another rate makes it pass over the next frame, so the frames after are lost |
  | MP3: every frame of the first frame's version, layer and rate | each frame is compared with the last header seen: one that differs is lost and replaces the values, and the playback rate stays the first's; the bitrate and the channel mode are not compared, so VBR plays |

  Accepted: VBR, any bitrate, ID3v1 and ID3v2 tags (inline ones are skipped while seeking), the Xing/Info frame
  (decoded as a silent frame), CRC-protected frames (the CRC is skipped). Notes, always accepted: an MP3 stream
  unlike the shipped ones (MPEG-1 32 kHz mono, 44.1 kHz mono/stereo/joint; MPEG-2 16 kHz mono, 22.05 kHz
  mono/stereo/joint), frames that change the channel mode (no shipped stream does), a break in the frame chain that
  Miles scans over, a cut last frame (Kingdom Reborn's 13 files), trailing bytes that are not a tag, an APE tag, a PCM
  WAV whose byte rate or block align disagree with its channels and bits (Miles reads neither), a legacy WAV unlike
  22,048 Hz mono 16-bit, a RIFF size past the end of the file (it only bounds the walk), bytes after the end it gives,
  a `data` chunk running past it (Miles plays them), bytes after the last chunk, and every `legacysounds/` name (the
  client never plays it).
- Refused unless `--allow-unverified-format` (`FormatPolicy::AllowUnverified`) turns them into warnings, for trying
  a file out in a test client:
  - MPEG-2.5. Miles plays it at the right rate, with the band tables of MPEG-2 (`miles_audio.md`); no shipped file is
    MPEG-2.5. This is known to be wrong rather than unknown, and no MPEG rate is left over: the header table holds
    only the nine rates the decoder takes.
  - A PCM WAV whose data is not whole sample frames: the mixer reads up to `frame - 1` bytes past the data [7.2c, a
    static reading], so one source frame of whatever follows, a possible click at the very end
    (`miles_playback_reference.md`).
- Refused here although Miles would take them, deliberately: each is a file no tool should write, and none is
  shipped. They stay refused under every policy.
  - WAV chunk ids in another case (`FMT `, `DATA`): Miles compares them ignoring case, our walk does not.
  - A `fmt ` tag of 0x55 (MP3 in a WAV): `mssmp3.asi` declares that wave tag, so Miles would take it. MP3 data belongs
    in an `.mp3` entry.
  - `WAVE_FORMAT_EXTENSIBLE` of another sample size than 16 bits (Miles checks only block align = channels × 2).
  - MP3: a free-format bitrate (index 0) and the reserved version bits `01`: `SeekFrameHeader` takes both, but no
    frame length follows from them.
  - `Sound.def` and `Music.def`: whitespace before `{` and before a trailing `#` is required here; the client also
    takes `5{1} 0` and `5 {1} 0#x`. Lines of more than 253 characters are refused, though the client reads a
    line of 254 whole too (`fgets` of 255 bytes leaves only its line feed, read next as an empty line).
  - `Config.txt`: the 510-byte line limit counts the CR of a CRLF line, which the client's text-mode read drops
    before its `fgets` of 0x200 bytes.
- `--convert`: a WAV entry takes any WAV `audio::decode` reads (8/16/24/32-bit PCM, 32/64-bit float, extensible)
  or an MP3, rewritten as a canonical 16-bit PCM WAV of the same rate and channels. No resampling (a pure-Rust
  option would be `rubato`), no MP3 encoder: encode with `lame --cbr -b 128` or `ffmpeg -c:a libmp3lame -b:a 128k`
  (LAME bindings are C).
- A replaced entry keeps its compression flag. An added one is stored like the shipped ones of its kind: MP3
  uncompressed, WAV and tables zlib. The copy goes to an absolute path other than the source; an output that is the
  source, or a link to it, is refused by file identity (`utils::output_file`), and a failed save leaves the output as
  it was. The same holds for every UOP writer built on `uop_entries::save_package_as` and for the Classic sound files.
- Names: by sound id (the row's MP3), legacy sound id (the row's `legacysounds/` WAV), music id, or entry name
  (`data/audio/...`, lowercase with `/`: names are hashed as written, as the client normalizes them).
- A playable sound is an MP3 entry and a table row naming it. A new id gets its row: `Sounds\folder\x.mp3` for a
  sound (which names both its MP3 and its legacy WAV), `Music/x.mp3` for music (`--loop`), checked like the shipped
  paths (`.mp3`, printable ASCII, no comma or `"`, an entry name of at most 254 bytes; sound ids up to 0xFFFE). The
  table is rewritten in id order with CRLF lines. An add stores the entry and its row together or neither: the
  table is written first and put back when the entry cannot be added. A legacy sound id gets no new row unless
  the package already holds the MP3 the row names (the client plays only that MP3): add the MP3 by sound id with
  the path first, then the WAV, which takes that row. An MP3 added by name must be one a row already names (a
  shipped silent row); anything else is refused, since the client would never play it. Replacing or adding a
  `legacysounds/` WAV stays allowed, with the note that the Enhanced Client does not play it.
- Kingdom Reborn: a sound id is the server's id, followed through `audio_effects.csv` (`ID#` = id + 1) to its
  structure's file (a structure starting with a digit is a structure handle, `0x10000 | n` for the n-th sound
  structure UOKR accepted). A server id without an effects row, added with a table path (`Sounds\folder\file.mp3`),
  gets a sound structure at the end of `audio_sounds.csv`, named as the shipped ones (`folder\file`) and with the
  parameters of 1,488 of the 1,561 shipped structures (`1.0-1.1` rate, mono, the rest `*`), and a row at the end of
  `audio_effects.csv`. Refused: a structure name taken, `s_default`, or starting with a digit (the effects table would
  read it as a handle). Entries are also replaced or added by name.

### Classic sounds (`ClassicSoundEditor`, `uocf-cli sound import`, editor "Replace slot...")

- `sound.mul` layout in all three MUL clients: the slots back to back in index order from offset 0; index entry `i` is
  `(offset, length, i + 1)`, empty `(-1, -1, i + 1)`. The writer keeps each entry's third field and the empty entries
  as read; a slot past the end extends the index with empty entries.
- A replaced slot keeps its 40-byte header (a new `--name` overwrites the start of the name field and a NUL). A new
  slot gets the name and zeros, which is safe: no client reads bytes 0..40.
- Slot ids go up to 1667, the highest the client plays.
- Input: 16-bit PCM mono WAV at 22,048 Hz, the rate the client plays, copied as is; 22,050 Hz (the nominal rate,
  and the label of 424 Enhanced legacy WAVs) is still taken, with a note that it plays 0.01% slower. Other rates
  are refused: they would play at the wrong speed. `--convert` decodes any WAV or MP3 at those rates and downmixes
  to mono (`ffmpeg -ar 22048 -ac 1 -c:a pcm_s16le`).
- Verdata is not applied or written. The `sound.mul` pair is edited when present, as `SoundMap` reads it.

### `Sound.def` and `Music.def` (`DefTranslationTable::to_text`, `set`, `remove`)

Every line read is written back as it was (blank and `#` lines, spacing, dropped lines), with the line end of the
first line and the final line end or none, so any file the parser takes round-trips byte for byte. A line set
after parsing is written `id {a, b} extra`; ids and targets go up to 32,767 (`%hd`).

## Still unknown about the clients

1. The names of the three file lists, the two unnamed MP3s and the unnamed WAV (nothing reads them).
2. Which of two `audio_effects.csv` rows of an id Kingdom Reborn keeps, and the reader of its `audio_music.csv`.
3. How a cut last frame sounds: both 7.2c and 7.0x play it partly from stale buffer bytes, so a short glitch is
   possible ([traced](miles_playback_reference.md#mp3-start-end-and-looping)), but nobody has listened to it.
