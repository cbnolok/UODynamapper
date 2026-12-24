# UO Client Patcher

`uo-client-patcher-gui` changes settings that are built into a client's executable: the size of each facet (map), the
login server and the encryption. It never changes the original. It writes a patched copy, with a small manifest file
beside it.

It opens the 32-bit executables of three client families: Classic (`client.exe`), Enhanced Client (`UOSA.exe`) and
Kingdom Reborn (`UOKR.exe`). It finds each setting by the shape of the code, so builds that are not in its list can work
too.

## Patch a client

1. Press **Open executable…**, or drop the file on the window.
2. Read section 1. It says **Can be patched**, or why not.
3. Edit the facets, the split or the login server. Each section stays as it is until you change something.
4. If you changed a facet size, run the data check against your client folder.
5. Read the list of changes in section 6 and press **Save as…**.
6. Start the copy from the client folder.

The copy is then open in the window, so you can go on editing it.

## The window

### 1. Executable

The family, the version, the known build it matches (if any) and where the facet table is. For Classic, also whether the
client applies the `mapdif` and `stadif` patch files. A file cannot be patched when it carries an Authenticode
signature, or when its facet sizes were already changed by another tool.

Early Classic clients (1.23 to 1.25.36) have no facet table here. For them only the encryption and the login server can
be changed.

### 2. Facets

One row per facet, with the stock size, the size in this file and the new one. Sizes are in squares, in multiples of 8.
Multiples of 64 suit Enhanced Client and Kingdom Reborn best, since their map files are cut in sectors of 64 squares.
**Revert** goes back to the file's value and **Stock** to the shipped one.

Classic has two more fields, **Wrap W** and **Wrap H**: the part of the map that wraps around at its edges, like
Felucca's ocean. A wrap that equals the old size follows the new size until you type one. Felucca and Trammel wrap at
5120, less than their width, so their **Wrap W** stays.

The executable and the map files must agree. A new size here also needs map files of that size, which
[`uocf-cli facet convert --size`](../uocf-cli/README.md#maps-and-facets) writes.

### 3. Split / seam

In Felucca and Trammel, the column x = 5120 is the border between the main land and the area with the dungeons and the
Lost Lands. The clients treat it in two ways:

- In the Enhanced Client it is a **split**: no map chunk is built across it.
- In Classic it is a **seam**: the radar and the walk test stop wrapping there. It should equal Felucca's wrap width,
  and a button sets that.
- Kingdom Reborn has none.

Keep it, move it to another column, or disable it.

### 4. Data check

Compares the map files of a client folder with the sizes in section 2, and lists each file as ok, mismatch or absent. It
only reads.

### 5. Login server

The server the client connects to, and its encryption. Two pages cover them:

- [Login server](docs/LOGIN_SERVER.md): the address, for each family. For Classic, this section edits `login.cfg` and
  saves it with a button of its own, apart from the executable.
- [Encryption](docs/ENCRYPTION.md): what each control removes, and what the server must accept.

### 6. Preview and write

Every edit, its warnings, and every byte that will change. Nothing is written until **Save as…**.

## What it writes

| File | Content |
|---|---|
| `<copy>.exe` | The patched executable. It may be beside the original, but never over it |
| `<copy>.exe.facet-dims.json` | The manifest: the original's hash, its stock values and each patch step |

Keep the manifest beside the copy. Without it, a copy with changed facet sizes cannot be patched again. An existing copy
of the same name is replaced, with its manifest.

## Command line

`uocf-cli` does the same work without a window: `exe show`, `exe check-data`, `exe patch`, `login show` and
`login set`. See [Client executables and login](../uocf-cli/README.md#client-executables-and-login).

Research notes for developers are listed in [docs](docs/README.md).
