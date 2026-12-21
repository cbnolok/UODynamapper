# classic-compressed-cliloc

How the current Classic client reads its compressed `Cliloc.*` files, and the layout `uocf` writes for them
(`lib/uocf/src/enhanced/strings/localized_strings.rs`, `read_classic_cliloc` and `write_classic_cliloc`). Every
result is marked **confirmed** (read in the code or measured on the shipped files) or **not traced**.

## Program

| Program | Source | PE version | SHA-256 |
|---|---|---|---|
| `client.exe` | `_Ultima Online Classic fp/client.exe` | 7.0.115.0 (`VS_FIXEDFILEINFO`) | `694afa07dc850ec9ffbe156dcd7d9ff5fa2eb57f6b398a16d43aa63f3a9bfe40` |

The addresses below hold for this build only. The client folders are under `/mnt/dati/_proj_local/_uo_clients/`.
Do not commit the binary or anything extracted from it.

## How it was traced

No Ghidra project holds this build, so the code was read in a plain disassembly (the program was never executed):

```
objdump -d -M intel --no-show-raw-insn client.exe > client.asm   # keep it in scratch, not in the repository
grep -n 'push   0x6c2908' client.asm                              # the callers that pass "cliloc"
```

`.rdata` holds `"%s.%s"` at 0x6c28f8, `"%s.enu"` at 0x6c2900, `"cliloc"` at 0x6c2908, `"Decoding failed!"` at 0x6c28e4,
`"enu"` at 0x6ac134 and `"rb"` at 0x6aedf8. From the callers of 0x58ffe0, the functions follow by their calls.

## Findings

- **confirmed** 0x58ffe0, the constructor of a string table, is called with `"cliloc"` (0x590260, 0x5907f3,
  0x590843). It formats `"%s.enu"` and loads that file (0x58f9b0). When the language is not `"enu"` (`strncmp`
  of 3 bytes), it formats `"%s.%s"` and loads that file too.
- **confirmed** 0x58f9b0 opens the file `"rb"`, takes its size with `fseek`/`ftell`, reads it whole and makes
  an output buffer of the file size minus 4 bytes. It calls 0x58f8d0 (output, output length, file bytes, file
  size). When that fails it reports `"Decoding failed!"` and keeps no string. Otherwise it parses the output as the
  usual table: `u32` and `u16` headers, then entries of `u32` number, `u8` flag, `u16` length and the text.
- **confirmed** 0x58f8d0 fails on a file shorter than 4 bytes. It takes the first `u32` XOR 0x8E2C9A3D as the
  table's length (0x58f8ee) and decodes the rest with 0x58f600. It fails when the decoded table is longer than the
  output buffer, then copies the table out. **No path reads a plain table**: this client decodes every `Cliloc.*`
  file, so a file it reads must be in the compressed form.
- **confirmed** The length word and the stream are those of the Mythic codec that `uocf` already had for UOP
  entries (`uop_container::compression::mythic_decompress`: the length XOR `LENGTH_KEY`, then the BWT and
  move-to-front stages). A table under 16 MiB keeps 0x8E as byte 3 of the file, the byte by which readers such as
  `classic::cliloc` tell the two forms apart.
- **confirmed** The eight shipped files (`chs`, `cht`, `deu`, `enu`, `esp`, `fra`, `jpn`, `kor`) are each
  16,396 bytes longer than the table they hold, and the bytes after the stream are zeros. The Mythic encoder plus
  zeros up to that length gives all eight back byte for byte, through KDL too (the ignored test
  `classic_cliloc_files_write_back_through_the_table_format` in `lib/uocf/tests/real_files/string_tables_client_files.rs`,
  run with `UO_CC_CLIENT_DIR` set to that folder).
- **not traced** Whether the client needs the zero padding: `uocf` writes it, so its files have the shipped layout.
  The 7.0.102.3 client (`_Ultima Online Classic`) ships plain `Cliloc.*` files; its loader was not read.
